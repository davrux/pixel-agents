//! Behaviour of the house widgets through AccessKit: names, clicks, selection state, and the
//! pure geometry (docks, popovers, text limits, the password alphabet).

use egui::{Id, Pos2, Rect, Role, vec2};
use egui_kittest::kittest::Queryable;
use pa_kit::dialogs::{PASSWORD_ALPHABET, generate_password};
use pa_kit::testing::{harness, harness_state};
use pa_kit::{
    ButtonKind, Dock, MATRIX_DOCK, MUMBLE_DOCK, MenuRowKind, TextField, btn, chip, chip_on,
    dock_width, hud_gap, icon_btn, list_row, menurow, menurow_kind, panel, place_popover, seg,
    truncate_utf16, utf16_len,
};

#[test]
fn buttons_are_named_and_clickable() {
    let mut clicks = Vec::new();
    {
        let mut h = harness(|_| {});
        h.run();
    }
    let mut state = (Vec::<&'static str>::new(), 0usize);
    let mut h = harness_state((520.0, 300.0), &mut state, |ui, st| {
        if btn(ui, "Cancel", ButtonKind::Normal, false).clicked() {
            st.0.push("cancel");
        }
        if btn(ui, "Save", ButtonKind::Primary, true).clicked() {
            st.0.push("save");
        }
        if btn(ui, "Delete", ButtonKind::Danger, false).clicked() {
            st.0.push("delete");
        }
        if icon_btn(ui, "🎲", "Roll the dice", true).clicked() {
            st.0.push("dice");
        }
        if let Some(i) = seg(ui, &["One", "Two", "Three"], st.1) {
            st.1 = i;
            st.0.push("seg");
        }
    });
    h.run();
    h.get_by_label("Save").click();
    h.run();
    h.get_by_label("Roll the dice").click();
    h.run();
    h.get_by_label("Three").click();
    h.run();
    h.get_by_label("Two").click();
    h.run();
    clicks.extend(h.state().0.iter().copied());
    assert_eq!(**h.state(), (vec!["save", "dice", "seg", "seg"], 1));
    assert!(clicks.contains(&"seg"));
}

#[test]
fn a_selected_segment_is_not_reported_again() {
    let mut count = 0;
    let mut h = harness_state((400.0, 120.0), &mut count, |ui, c| {
        if seg(ui, &["A", "B"], 0).is_some() {
            **c += 1;
        }
    });
    h.run();
    h.get_by_label("A").click();
    h.run();
    assert_eq!(**h.state(), 0);
}

#[test]
fn chips_and_menu_rows_expose_their_state() {
    let mut h = harness(|ui| {
        chip(ui, "Off chip");
        chip_on(ui, "On chip", true);
        menurow(ui, "Space", Some("3 zones"));
        menurow_kind(ui, "Here", None, MenuRowKind::Here);
        list_row(ui, true, |ui| {
            ui.label("row");
        });
    });
    h.run();
    h.get_by_label("Off chip");
    h.get_by_label("On chip");
    h.get_by_label("Space 3 zones");
    h.get_by_label("Here");
}

#[test]
fn the_panel_head_closes_it() {
    let mut closed = false;
    let mut h = harness_state((460.0, 240.0), &mut closed, |ui, c| {
        if panel(ui, "Help", true, |ui| {
            ui.label("body");
        }) {
            **c = true;
        }
    });
    h.run();
    assert!(!**h.state());
    h.get_by_label("Close").click();
    h.run();
    assert!(**h.state());
}

#[test]
fn a_text_field_obeys_its_utf16_limit() {
    assert_eq!(utf16_len("a🎲b"), 4);
    let mut s = String::from("abcd🎲ef");
    truncate_utf16(&mut s, 5);
    assert_eq!(s, "abcd", "a surrogate pair is never cut in half");
    truncate_utf16(&mut s, 5);
    assert_eq!(s, "abcd");
    let mut text = String::new();
    let mut h = harness_state((420.0, 120.0), &mut text, |ui, t| {
        TextField {
            label: "Name".into(),
            max_utf16: Some(5),
            ..TextField::default()
        }
        .show(ui, t);
    });
    h.run();
    let input = h.get_by_role(Role::TextInput);
    input.focus();
    h.run();
    h.get_by_role(Role::TextInput).type_text("abcdefghij");
    h.run();
    assert_eq!(h.state().as_str(), "abcde");
}

#[test]
fn a_placeholder_names_an_unlabelled_field() {
    let mut text = String::new();
    let mut h = harness_state((420.0, 120.0), &mut text, |ui, t| {
        TextField {
            placeholder: "Search".into(),
            ..TextField::default()
        }
        .show(ui, t);
    });
    h.run();
    h.get_by_label("Search");
}

#[test]
fn the_password_generator_draws_twelve_characters_of_the_alphabet() {
    let mut seen = std::collections::HashMap::<char, usize>::new();
    for _ in 0..20_000 {
        let p = generate_password();
        assert_eq!(p.chars().count(), 12);
        for c in p.chars() {
            assert!(PASSWORD_ALPHABET.contains(c), "{c}");
            *seen.entry(c).or_default() += 1;
        }
    }
    assert_eq!(PASSWORD_ALPHABET.chars().count(), 56);
    assert_eq!(seen.len(), 56, "every character is reachable");
    // DEV-27: uniform. 240 000 draws over 56 characters is about 4 286 each (sigma 65, so the
    // spread of the 56 counts stays near +-3.5 sigma, a ratio under 1.1); `byte % 56` would give
    // the first 32 characters 5/256 and the rest 4/256, a 25 % excess that the 1.15 bound catches.
    // (At 24 000 draws the same bound of 1.35 failed one run in about fifty on pure chance.)
    let max = *seen.values().max().unwrap() as f64;
    let min = *seen.values().min().unwrap() as f64;
    assert!(max / min < 1.15, "spread {min}..{max}");
}

#[test]
fn dock_widths_follow_the_css_contract() {
    // clamp(desired, min = minRem * rem, max = max(min, 0.34 * windowWidth))
    assert_eq!(dock_width(520.0, MATRIX_DOCK, 2000.0), 520.0);
    assert_eq!(dock_width(100.0, MATRIX_DOCK, 2000.0), 400.0, "min 20 rem");
    assert_eq!(dock_width(900.0, MATRIX_DOCK, 2000.0), 680.0, "max 34 %");
    assert_eq!(
        dock_width(900.0, MATRIX_DOCK, 800.0),
        400.0,
        "max never below min"
    );
    assert_eq!(dock_width(480.0, MUMBLE_DOCK, 2000.0), 480.0);
    assert_eq!(dock_width(10.0, MUMBLE_DOCK, 2000.0), 360.0, "min 18 rem");
    // Reflow: the desired width is kept, so a squeezed window gets its width back.
    let d = Dock {
        left: Some(560.0),
        right: None,
        dragging: false,
    };
    assert_eq!(d.effective(1000.0).0, 400.0);
    assert_eq!(d.effective(2000.0).0, 560.0);
    assert_eq!(d.effective(2000.0).1, 0.0, "a closed window is 0");
    assert!(d.left_compact(1000.0), "400 px < 23 rem");
    assert!(!d.left_compact(2000.0));
    assert_eq!(hud_gap(1920.0, 520.0, 480.0, 0.0), 920.0);
}

#[test]
fn docks_leave_the_middle_to_the_world_and_a_grip_resizes() {
    let mut dock = Dock {
        left: Some(500.0),
        right: Some(400.0),
        dragging: false,
    };
    let mut central = Rect::NOTHING;
    let mut h = harness_state((1600.0, 700.0), &mut dock, |ui, d| {
        central = d.show(
            ui.ctx(),
            |ui| {
                ui.label("left");
            },
            |ui| {
                ui.label("right");
            },
        );
    });
    h.run();
    drop(h);
    assert_eq!(central.left(), 500.0);
    assert_eq!(central.right(), 1200.0);

    // Dragging the left window's grip (on its inner edge) right by 60 px widens it.
    let mut dock = Dock {
        left: Some(500.0),
        right: None,
        dragging: false,
    };
    let mut h = harness_state((1600.0, 700.0), &mut dock, |ui, d| {
        d.show(
            ui.ctx(),
            |ui| {
                ui.label("left");
            },
            |_| {},
        );
    });
    h.run();
    let grip = Pos2::new(500.0 - 5.0, 300.0);
    h.hover_at(grip);
    h.drag_at(grip);
    h.run();
    h.hover_at(grip + vec2(60.0, 0.0));
    h.run();
    h.drop_at(grip + vec2(60.0, 0.0));
    h.run();
    let w = h.state().left.unwrap();
    // egui starts a drag only after a few px of movement, which the delta does not include.
    assert!(w > 530.0 && w <= 560.0, "grew to {w}");
    assert!(!h.state().dragging, "released");
}

#[test]
fn popovers_stay_on_screen_and_prefer_below() {
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let size = vec2(200.0, 150.0);
    let anchor = Rect::from_min_size(Pos2::new(100.0, 40.0), vec2(80.0, 30.0));
    assert_eq!(
        place_popover(anchor, size, screen),
        Pos2::new(100.0, 74.0),
        "below, flush left"
    );
    // Too far right: shifted left to fit.
    let right = Rect::from_min_size(Pos2::new(760.0, 40.0), vec2(30.0, 30.0));
    assert_eq!(place_popover(right, size, screen).x, 600.0);
    // No room below: flips above.
    let low = Rect::from_min_size(Pos2::new(100.0, 560.0), vec2(80.0, 30.0));
    let p = place_popover(low, size, screen);
    assert_eq!(p.y, 560.0 - 4.0 - 150.0);
    // Fits nowhere: clamped inside.
    let tall = vec2(200.0, 700.0);
    let p = place_popover(anchor, tall, screen);
    assert_eq!(p.y, 0.0);
    assert!(Rect::from_min_size(p, vec2(200.0, 600.0)).max.y <= 600.0);
}

#[test]
fn a_popover_reports_a_press_outside_it() {
    let mut dismissed = false;
    let mut h = harness_state((600.0, 400.0), &mut dismissed, |ui, d| {
        let anchor = Rect::from_min_size(Pos2::new(20.0, 20.0), vec2(60.0, 24.0));
        let r = pa_kit::popover(ui.ctx(), Id::unique("pop"), anchor, 240.0, |ui| {
            ui.label("inside");
        });
        if r.dismissed {
            **d = true;
        }
    });
    h.run();
    h.get_by_label_contains("inside");
    h.hover_at(Pos2::new(500.0, 350.0));
    h.drag_at(Pos2::new(500.0, 350.0));
    h.run();
    assert!(**h.state());
}

/// One row of chrome has one height. Each control used to take its height from the glyphs it
/// happened to contain, and an emoji, a symbol from a fallback font and plain letters all have
/// different line metrics, so a menu bar came out with every button a different size.
#[test]
fn one_line_chrome_has_one_height_whatever_glyphs_it_holds() {
    // Plain letters, a colour emoji, an emoji alone, and symbols the pixel font does not carry.
    const LABELS: [&str; 6] = [
        "Audio",
        "🎲 Audio",
        "👁",
        "\u{2709} Matrix",
        "\u{2630}",
        "uponu \u{25be}",
    ];
    let mut heights: [Vec<f32>; 4] = Default::default();
    let mut h = harness_state((900.0, 700.0), &mut heights, |ui, hs| {
        for v in hs.iter_mut() {
            v.clear();
        }
        ui.horizontal(|ui| {
            for l in LABELS {
                hs[0].push(icon_btn(ui, l, "", false).rect.height());
            }
        });
        ui.horizontal(|ui| {
            for l in LABELS {
                hs[1].push(btn(ui, l, ButtonKind::Normal, false).rect.height());
            }
        });
        for l in LABELS {
            hs[2].push(menurow(ui, l, Some("👁 detail")).rect.height());
        }
        let before = ui.cursor().top();
        ui.push_id("glyphs", |ui| seg(ui, &["Sound", "🎲 Look", "\u{2709}"], 0));
        let with_glyphs = ui.cursor().top() - before;
        let before = ui.cursor().top();
        ui.push_id("plain", |ui| seg(ui, &["Sound", "Look", "Keys"], 0));
        hs[3].extend([with_glyphs, ui.cursor().top() - before]);
    });
    h.run();
    for (what, hs) in ["icon_btn", "btn", "menurow", "seg"]
        .iter()
        .zip(h.state().iter())
    {
        assert!(
            hs.iter().all(|x| (x - hs[0]).abs() < 0.01),
            "{what} heights differ: {hs:?}"
        );
    }
}
