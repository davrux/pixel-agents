//! `openPaDialog` (ui.md 3.15, UI-68): one at a time, auto Cancel, `dismissable: false`, a handler
//! returning false keeps it open, `on_close` exactly once.

use std::sync::{Arc, Mutex};

use egui::{Key, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use pa_kit::testing::harness_state;
use pa_kit::{
    ButtonKind, KitIntent, ModalStack, PaDialog, PaDialogButton, close_pa_dialog, open_pa_dialog,
    pa_dialog_open,
};

type Log = Arc<Mutex<Vec<String>>>;

struct App {
    stack: ModalStack,
    out: Vec<KitIntent>,
}

fn app<'a>() -> Harness<'a, App> {
    let mut h = harness_state(
        (640.0, 420.0),
        App {
            stack: ModalStack::default(),
            out: Vec::new(),
        },
        |ui, a| {
            a.stack.show(ui.ctx(), &mut a.out);
        },
    );
    h.run();
    h
}

fn log(l: &Log, s: &str) {
    l.lock().unwrap().push(s.to_owned());
}

fn dialog(l: &Log, name: &str, dismissable: bool, keep_open: bool) -> PaDialog {
    let (l1, l2, l3) = (l.clone(), l.clone(), l.clone());
    let n = name.to_owned();
    let mut d = PaDialog::new(format!("Title {name}"), |ui, _| {
        ui.label("body");
    });
    d.dismissable = dismissable;
    d.buttons.push(PaDialogButton::new(
        format!("Go {name}"),
        Some(ButtonKind::Primary),
        move |_| {
            log(&l1, &format!("click {n}"));
            !keep_open
        },
    ));
    d.on_cancel = Some(Box::new(move || log(&l2, "cancel")));
    d.on_close = Some(Box::new(move || log(&l3, "close")));
    d
}

fn entries(l: &Log) -> Vec<String> {
    l.lock().unwrap().clone()
}

#[test]
fn auto_cancel_precedes_the_buttons_and_cancel_runs_on_cancel_then_on_close() {
    let l: Log = Default::default();
    let mut h = app();
    open_pa_dialog(&mut h.state_mut().stack, dialog(&l, "a", true, false));
    h.run();
    assert!(pa_dialog_open(&h.state().stack));
    let x = |h: &Harness<'_, App>, t: &str| h.get_by_label(t).rect().center().x;
    assert!(x(&h, "Cancel") < x(&h, "Go a"), "Cancel, then the buttons");
    assert!(
        h.get_by_label("Cancel").is_focused(),
        "first control focused"
    );
    h.get_by_label("Cancel").click();
    h.run();
    assert_eq!(entries(&l), ["cancel", "close"]);
    assert!(!pa_dialog_open(&h.state().stack));
}

#[test]
fn a_button_closes_without_on_cancel_unless_it_returns_false() {
    let l: Log = Default::default();
    let mut h = app();
    open_pa_dialog(&mut h.state_mut().stack, dialog(&l, "a", true, false));
    h.run();
    h.get_by_label("Go a").click();
    h.run();
    assert_eq!(entries(&l), ["click a", "close"]);

    let l: Log = Default::default();
    open_pa_dialog(&mut h.state_mut().stack, dialog(&l, "b", true, true));
    h.run();
    h.get_by_label("Go b").click();
    h.run();
    assert_eq!(entries(&l), ["click b"], "false keeps it open");
    assert!(pa_dialog_open(&h.state().stack));
    h.get_by_label("Go b").click();
    h.run();
    assert_eq!(entries(&l), ["click b", "click b"]);
    assert!(pa_dialog_open(&h.state().stack));
}

#[test]
fn esc_and_backdrop_cancel_and_the_close_chip_cancels() {
    for how in 0..3 {
        let l: Log = Default::default();
        let mut h = app();
        open_pa_dialog(&mut h.state_mut().stack, dialog(&l, "a", true, false));
        h.run();
        match how {
            0 => h.key_press(Key::Escape),
            1 => {
                let p = Pos2::new(8.0, 8.0);
                h.hover_at(p);
                for pressed in [true, false] {
                    h.event(egui::Event::PointerButton {
                        pos: p,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
            }
            _ => h.get_by_label("Close").click(),
        }
        h.run();
        assert_eq!(entries(&l), ["cancel", "close"], "way {how}");
    }
}

#[test]
fn not_dismissable_has_no_cancel_no_close_chip_and_ignores_esc_and_backdrop() {
    let l: Log = Default::default();
    let mut h = app();
    open_pa_dialog(&mut h.state_mut().stack, dialog(&l, "a", false, false));
    h.run();
    assert!(h.query_by_label("Cancel").is_none());
    assert!(h.query_by_label("Close").is_none());
    assert!(h.get_by_label("Go a").is_focused(), "first button focused");
    h.key_press(Key::Escape);
    h.run();
    let p = Pos2::new(8.0, 8.0);
    h.hover_at(p);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    h.run();
    assert!(entries(&l).is_empty(), "{:?}", entries(&l));
    assert!(pa_dialog_open(&h.state().stack));
    h.get_by_label("Go a").click();
    h.run();
    assert_eq!(entries(&l), ["click a", "close"]);
}

#[test]
fn opening_a_second_replaces_the_first_closing_it_exactly_once_without_cancel() {
    let l: Log = Default::default();
    let mut h = app();
    open_pa_dialog(&mut h.state_mut().stack, dialog(&l, "a", true, false));
    h.run();
    open_pa_dialog(&mut h.state_mut().stack, dialog(&l, "b", true, false));
    h.run();
    assert_eq!(entries(&l), ["close"], "a closed once, no cancel");
    assert_eq!(h.state().stack.len(), 1);
    assert!(h.query_by_label("Go a").is_none());
    h.get_by_label("Go b");
}

#[test]
fn close_pa_dialog_acts_as_cancel_and_dropping_the_stack_still_fires_on_close_once() {
    let l: Log = Default::default();
    let mut h = app();
    assert!(!close_pa_dialog(&mut h.state_mut().stack));
    open_pa_dialog(&mut h.state_mut().stack, dialog(&l, "a", true, false));
    assert!(close_pa_dialog(&mut h.state_mut().stack));
    h.run();
    assert_eq!(entries(&l), ["cancel", "close"]);
    assert!(!pa_dialog_open(&h.state().stack));

    let l: Log = Default::default();
    let mut s = ModalStack::default();
    open_pa_dialog(&mut s, dialog(&l, "z", true, false));
    drop(s);
    assert_eq!(entries(&l), ["close"]);
}

/// A dialog with a default button: it has the focus from the start and Enter presses it. Without
/// one the focus starts on Cancel, so Enter cancelled (what `Send this picture?` did).
#[test]
fn a_default_button_has_the_focus_and_enter_presses_it() {
    let l: Log = Default::default();
    let mut h = app();
    let mut d = dialog(&l, "a", true, false);
    d.enter = Some(0);
    open_pa_dialog(&mut h.state_mut().stack, d);
    h.run();
    assert!(h.get_by_label("Go a").is_focused(), "the default is focused");
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(entries(&l), ["click a", "close"]);
    assert!(!pa_dialog_open(&h.state().stack));

    // Enter in the very frame the dialog appears (the key was already on its way): still the
    // default, although nothing has the focus yet.
    let l: Log = Default::default();
    let mut d = dialog(&l, "b", true, false);
    d.enter = Some(0);
    open_pa_dialog(&mut h.state_mut().stack, d);
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(entries(&l), ["click b", "close"]);

    // A handler that keeps the dialog open keeps it open on Enter too.
    let l: Log = Default::default();
    let mut d = dialog(&l, "c", true, true);
    d.enter = Some(0);
    open_pa_dialog(&mut h.state_mut().stack, d);
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(entries(&l), ["click c"]);
    assert!(pa_dialog_open(&h.state().stack));
    close_pa_dialog(&mut h.state_mut().stack);
    h.run();
}

/// The focus moved to Cancel on purpose: Enter there cancels, it does not press the default.
#[test]
fn enter_on_cancel_cancels_even_with_a_default_button() {
    let l: Log = Default::default();
    let mut h = app();
    let mut d = dialog(&l, "a", true, false);
    d.enter = Some(0);
    open_pa_dialog(&mut h.state_mut().stack, d);
    h.run();
    h.get_by_label("Cancel").focus();
    h.run();
    assert!(h.get_by_label("Cancel").is_focused());
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(entries(&l), ["cancel", "close"]);
}

/// Without a default nothing changed: the focus starts on Cancel and Enter is not a window key.
#[test]
fn without_a_default_enter_only_activates_the_focused_button() {
    let l: Log = Default::default();
    let mut h = app();
    open_pa_dialog(&mut h.state_mut().stack, dialog(&l, "a", true, false));
    h.run();
    assert!(h.get_by_label("Cancel").is_focused());
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(entries(&l), ["cancel", "close"]);
}
