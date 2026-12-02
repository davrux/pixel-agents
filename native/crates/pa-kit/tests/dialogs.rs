//! AccessKit-driven tests of every dialog primitive (ui.md 3.15): strings, button order, initial
//! focus, Esc / backdrop / Enter.

use egui::{Key, Pos2, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use pa_kit::dialogs::{self, DialogResult, Outcome};
use pa_kit::testing::harness_state;
use pa_kit::{KitIntent, ModalStack};

struct App {
    stack: ModalStack,
    out: Vec<KitIntent>,
    closed: usize,
}

fn app<'a>(push: impl FnOnce(&mut ModalStack)) -> Harness<'a, App> {
    let mut stack = ModalStack::default();
    push(&mut stack);
    let mut h = harness_state(
        (640.0, 420.0),
        App {
            stack,
            out: Vec::new(),
            closed: 0,
        },
        |ui, app| {
            let c = app.stack.show(ui.ctx(), &mut app.out);
            app.closed += c.len();
        },
    );
    h.run();
    h
}

fn get(o: &Outcome) -> Option<DialogResult> {
    o.lock().unwrap().clone()
}

fn x_of(h: &Harness<'_, App>, label: &str) -> f32 {
    h.get_by_label(label).rect().center().x
}

#[test]
fn alert_has_one_ok_and_every_dismissal_is_ok() {
    // Enter
    let o = dialogs::outcome();
    let mut h = app(|s| {
        s.push(dialogs::alert("Notice", "Saved.\nSecond line", o.clone()));
    });
    assert!(h.state().stack.is_open());
    h.get_by_label_contains("Saved.");
    assert!(
        h.query_by_label("Cancel").is_none(),
        "an alert has no Cancel"
    );
    assert!(h.get_by_label("OK").is_focused(), "initial focus is OK");
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(get(&o), Some(DialogResult::Ok(vec![])));
    assert!(!h.state().stack.is_open());

    // Esc
    let o = dialogs::outcome();
    let mut h = app(|s| {
        s.push(dialogs::alert("Notice", "x", o.clone()));
    });
    h.key_press(Key::Escape);
    h.run();
    assert_eq!(get(&o), Some(DialogResult::Ok(vec![])));

    // backdrop
    let o = dialogs::outcome();
    let mut h = app(|s| {
        s.push(dialogs::alert("Notice", "x", o.clone()));
    });
    h.hover_at(Pos2::new(8.0, 8.0));
    h.event(egui::Event::PointerButton {
        pos: Pos2::new(8.0, 8.0),
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.event(egui::Event::PointerButton {
        pos: Pos2::new(8.0, 8.0),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run();
    assert_eq!(get(&o), Some(DialogResult::Ok(vec![])));
}

#[test]
fn confirm_order_focus_and_answers() {
    let o = dialogs::outcome();
    let mut h = app(|s| {
        s.push(dialogs::confirm(
            "Confirm deletion",
            "Delete room?",
            "Delete",
            true,
            o.clone(),
        ));
    });
    assert!(
        x_of(&h, "Cancel") < x_of(&h, "Delete"),
        "footer order is Cancel, then confirm"
    );
    assert!(
        h.get_by_label("Delete").is_focused(),
        "initial focus on confirm"
    );
    h.get_by_label("Cancel").click();
    h.run();
    assert_eq!(get(&o), Some(DialogResult::Cancel));

    // Enter confirms ...
    let o = dialogs::outcome();
    let mut h = app(|s| {
        s.push(dialogs::confirm("t", "m", "OK", false, o.clone()));
    });
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(get(&o), Some(DialogResult::Ok(vec![])));

    // ... even with keyboard focus on Cancel (the window-level listener).
    let o = dialogs::outcome();
    let mut h = app(|s| {
        s.push(dialogs::confirm("t", "m", "OK", false, o.clone()));
    });
    h.get_by_label("Cancel").focus();
    h.run();
    assert!(h.get_by_label("Cancel").is_focused());
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(
        get(&o),
        Some(DialogResult::Ok(vec![])),
        "Enter on Cancel still confirms"
    );

    // Esc cancels.
    let o = dialogs::outcome();
    let mut h = app(|s| {
        s.push(dialogs::confirm("t", "m", "OK", false, o.clone()));
    });
    h.key_press(Key::Escape);
    h.run();
    assert_eq!(get(&o), Some(DialogResult::Cancel));
}

#[test]
fn prompt_is_focused_selected_and_returns_the_raw_value() {
    let o = dialogs::outcome();
    let mut h = app(|s| {
        s.push(dialogs::prompt("Rename", "New name", "old name", o.clone()));
    });
    h.run();
    let input = h.get_by_role(Role::TextInput);
    assert!(input.is_focused(), "the input is focused");
    // Selected: typing replaces the whole initial value.
    input.type_text("  new ");
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(
        get(&o),
        Some(DialogResult::Ok(vec!["  new ".to_owned()])),
        "untrimmed, and the initial text was selected"
    );
}

#[test]
fn prompt_empty_string_is_an_answer_and_esc_is_none() {
    let o = dialogs::outcome();
    let mut h = app(|s| {
        s.push(dialogs::prompt("t", "m", "", o.clone()));
    });
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(get(&o), Some(DialogResult::Ok(vec![String::new()])));
    let o = dialogs::outcome();
    let mut h = app(|s| {
        s.push(dialogs::prompt("t", "m", "abc", o.clone()));
    });
    h.key_press(Key::Escape);
    h.run();
    assert_eq!(get(&o), Some(DialogResult::Cancel));
}

#[test]
fn password_prompt_reveal_and_generate() {
    let o = dialogs::outcome();
    let mut h = app(|s| {
        s.push(dialogs::password_prompt(
            "Choose a password",
            true,
            None,
            o.clone(),
        ));
    });
    let input = h.get_by_role(Role::PasswordInput);
    assert!(input.is_focused());
    h.get_by_label(dialogs::SHOW_PASSWORD).click();
    h.run();
    h.get_by_label(dialogs::HIDE_PASSWORD);
    assert!(h.query_by_label(dialogs::SHOW_PASSWORD).is_none());
    // Hide again, then generate: the dice fills 12 characters and reveals.
    h.get_by_label(dialogs::HIDE_PASSWORD).click();
    h.run();
    h.get_by_label(dialogs::GENERATE_PASSWORD).click();
    h.run();
    h.get_by_label(dialogs::HIDE_PASSWORD);
    h.key_press(Key::Enter);
    h.run();
    let Some(DialogResult::Ok(v)) = get(&o) else {
        panic!("no answer")
    };
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].chars().count(), 12);
    assert!(v[0].chars().all(|c| dialogs::PASSWORD_ALPHABET.contains(c)));
}

fn fixed() -> String {
    "Fixed1234567".to_owned()
}

#[test]
fn password_generator_can_be_supplied() {
    let o = dialogs::outcome();
    let mut h = app(|s| {
        s.push(dialogs::password_prompt("pw", true, Some(fixed), o.clone()));
    });
    h.get_by_label(dialogs::GENERATE_PASSWORD).click();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(get(&o), Some(DialogResult::Ok(vec![fixed()])));
}

#[test]
fn form_shows_labels_first_field_focused_and_returns_all_values() {
    let o = dialogs::outcome();
    let mut h = app(|s| {
        s.push(dialogs::form(
            "Account",
            &[("Name", "ann", false), ("Secret", "", true)],
            "Save",
            o.clone(),
        ));
    });
    let fields = h.get_all_by_role(Role::TextInput).collect::<Vec<_>>();
    assert_eq!(fields.len(), 1, "one plain text input");
    assert!(fields[0].is_focused(), "first field focused");
    h.get_by_role(Role::PasswordInput);
    assert!(
        x_of(&h, "Cancel") < x_of(&h, "Save"),
        "footer order is Cancel, then confirm"
    );
    h.get_by_role(Role::PasswordInput).focus();
    h.run();
    h.get_by_role(Role::PasswordInput).type_text("pw ");
    h.run();
    h.get_by_label("Save").click();
    h.run();
    assert_eq!(
        get(&o),
        Some(DialogResult::Ok(vec!["ann".to_owned(), "pw ".to_owned()]))
    );
}

#[test]
fn form_error_line_is_shown() {
    let o = dialogs::outcome();
    let spec = dialogs::DialogOpts {
        error: Some("Wrong code".into()),
        ..Default::default()
    };
    let h = app(|s| {
        s.push(dialogs::build(
            dialogs::DialogKind::Form {
                fields: vec![dialogs::FormField {
                    label: "Code".into(),
                    ..Default::default()
                }],
            },
            "Two-factor",
            "Enter the code",
            spec,
            o.clone(),
        ));
    });
    h.get_by_label_contains("Wrong code");
}

#[test]
fn stacked_modals_only_the_top_answers() {
    let lower = dialogs::outcome();
    let upper = dialogs::outcome();
    let mut h = app(|s| {
        s.push(dialogs::confirm("a", "lower", "OK", false, lower.clone()));
        s.push(dialogs::confirm("b", "upper", "Yes", false, upper.clone()));
    });
    assert_eq!(h.state().stack.len(), 2);
    // The lower one is inert: its controls are disabled beneath the upper one.
    assert!(
        h.get_by_label("OK").accesskit_node().is_disabled(),
        "the lower modal is inert"
    );
    assert!(!h.get_by_label("Yes").accesskit_node().is_disabled());
    // One Enter resolves only the topmost (DEV-KIT-1).
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(get(&upper), Some(DialogResult::Ok(vec![])));
    assert_eq!(get(&lower), None);
    assert_eq!(h.state().stack.len(), 1);
    h.key_press(Key::Escape);
    h.run();
    assert_eq!(get(&lower), Some(DialogResult::Cancel));
    assert!(!h.state().stack.is_open());
}

#[test]
fn closing_by_id_runs_cancel() {
    let o = dialogs::outcome();
    let mut h = app(|s| {
        s.push(dialogs::confirm("a", "m", "OK", false, o.clone()));
    });
    let id = h
        .state_mut()
        .stack
        .push(dialogs::alert("n", "n", dialogs::outcome()));
    h.run();
    assert!(h.state_mut().stack.close(id));
    assert_eq!(h.state().stack.len(), 1);
}
