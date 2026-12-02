//! Selection across blocks (gate S4): a drag from one `user_text_in` block into the next selects
//! the tail of the first and the head of the second, and Ctrl+A over the scope copies all blocks.

use egui::{Event, Modifiers, Pos2, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, HarnessBuilder};
use pa_kit::testing::setup;
use pa_kit::{KitIntent, RichText, SelectionScope, UserTextOpts, user_text_in};

struct S {
    scope: SelectionScope,
    out: Vec<KitIntent>,
}

fn harness() -> Harness<'static, S> {
    let mut h = HarnessBuilder::default()
        .with_size(Vec2::new(400.0, 200.0))
        .with_pixels_per_point(1.0)
        .with_context_setup(setup)
        .build_ui_state(
            |ui, s: &mut S| {
                s.scope.begin_frame();
                for (i, t) in ["alpha one", "beta two"].iter().enumerate() {
                    user_text_in(
                        ui,
                        &mut s.scope,
                        i,
                        &RichText::plain(*t),
                        &UserTextOpts::default(),
                        &mut s.out,
                    );
                }
                let ui2: &egui::Ui = ui;
                s.scope.finish(ui2, &mut s.out);
            },
            S {
                scope: SelectionScope::default(),
                out: Vec::new(),
            },
        );
    h.run();
    h
}

fn rect(h: &Harness<'_, S>, t: &str) -> egui::Rect {
    h.get_by(|n| n.value().as_deref() == Some(t)).rect()
}

#[test]
fn a_drag_across_two_blocks_copies_the_tail_and_the_head() {
    let mut h = harness();
    let a = rect(&h, "alpha one");
    let b = rect(&h, "beta two");
    // From the middle of "alpha one" to the middle of "beta two".
    let start = Pos2::new(a.left() + a.width() * 0.5, a.center().y);
    let end = Pos2::new(b.left() + b.width() * 0.5, b.center().y);
    h.hover_at(start);
    h.drag_at(start);
    h.run();
    h.hover_at(end);
    h.run();
    h.drop_at(end);
    h.run();
    h.event(Event::Copy);
    h.run();
    let [KitIntent::Copy(t)] = h.state().out.as_slice() else {
        panic!("no copy: {:?}", h.state().out)
    };
    let (first, second) = t
        .split_once('\n')
        .unwrap_or_else(|| panic!("no block break in {t:?}"));
    assert!(!first.is_empty() && "alpha one".ends_with(first), "{t:?}");
    assert!(
        !second.is_empty() && "beta two".starts_with(second),
        "{t:?}"
    );
}

#[test]
fn select_all_copies_every_block() {
    let mut h = harness();
    let a = rect(&h, "alpha one");
    let p = a.center();
    h.hover_at(p);
    h.drag_at(p);
    h.run();
    h.drop_at(p + egui::vec2(6.0, 0.0));
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.run();
    h.event(Event::Copy);
    h.run();
    let [KitIntent::Copy(t)] = h.state().out.as_slice() else {
        panic!("no copy: {:?}", h.state().out)
    };
    assert!(t.contains("alpha one") && t.contains("beta two"), "{t:?}");
}
