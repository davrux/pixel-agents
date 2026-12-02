//! VirtualList: 10 000 variable rows cost at most 1 ms a frame, and the first visible row stays
//! where it is when rows are prepended.

#![allow(clippy::print_stderr)]

use std::time::{Duration, Instant};

use egui::vec2;
use pa_kit::testing::harness_state;
use pa_kit::{KitIntent, RichText, UserTextOpts, VirtualList, user_text_ext};

struct S {
    list: VirtualList,
    keys: Vec<u64>,
    seen: Vec<(u64, f32)>,
    best: Duration,
    frames: u32,
}

fn height_of(key: u64) -> f32 {
    20.0 + (key % 5) as f32 * 8.0
}

fn show(ui: &mut egui::Ui, s: &mut S) {
    let t = Instant::now();
    s.seen.clear();
    let keys = s.keys.clone();
    let seen = &mut s.seen;
    s.list.show(ui, &keys, |ui, i| {
        let k = keys[i];
        seen.push((k, ui.min_rect().top()));
        let mut out: Vec<KitIntent> = Vec::new();
        user_text_ext(
            ui,
            &RichText::plain(format!("row {k}")),
            &UserTextOpts {
                selectable: false,
                wrap: false,
                ..UserTextOpts::default()
            },
            &mut out,
        );
        let used = ui.min_rect().height();
        ui.allocate_space(vec2(1.0, (height_of(k) - used).max(0.0)));
    });
    let dt = t.elapsed();
    s.frames += 1;
    if s.frames > 8 {
        s.best = s.best.min(dt);
    }
}

fn state(n: u64) -> S {
    S {
        list: VirtualList::default(),
        keys: (1_000..1_000 + n).collect(),
        seen: Vec::new(),
        best: Duration::MAX,
        frames: 0,
    }
}

#[test]
fn ten_thousand_variable_rows_fit_in_a_millisecond() {
    let mut h = harness_state((420.0, 360.0), state(10_000), show);
    h.run();
    for _ in 0..40 {
        h.state_mut().list.scroll_to(0.0);
        h.step();
    }
    // Steady state, standing still at the top, then somewhere in the middle.
    let top = h.state().best;
    h.state_mut().best = Duration::MAX;
    h.state_mut().list.scroll_to(200_000.0);
    h.run();
    for _ in 0..40 {
        h.step();
    }
    let mid = h.state().best;
    let built = h.state().list.built_last_frame;
    assert!(built > 0 && built < 40, "built {built} rows");
    eprintln!("vlist 10000 rows: top {top:?}, middle {mid:?}, rows built {built}");
    assert!(top <= Duration::from_millis(1), "top {top:?}");
    assert!(mid <= Duration::from_millis(1), "middle {mid:?}");
}

#[test]
fn prepending_keeps_the_first_visible_row_where_it_was() {
    let mut h = harness_state((420.0, 360.0), state(400), show);
    h.run();
    h.state_mut().list.scroll_to(3_000.0);
    h.run();
    h.run();
    let before: Vec<(u64, f32)> = h.state().seen.clone();
    let (anchor, y_before) = before[2];
    // Prepend 50 older rows.
    let mut keys: Vec<u64> = (900..950).collect();
    keys.extend(h.state().keys.iter().copied());
    h.state_mut().keys = keys;
    h.run();
    h.run();
    let after = &h.state().seen;
    let y_after = after
        .iter()
        .find(|(k, _)| *k == anchor)
        .unwrap_or_else(|| panic!("anchor row {anchor} is no longer visible: {after:?}"))
        .1;
    assert!(
        (y_after - y_before).abs() <= 1.0,
        "the anchor row moved from {y_before} to {y_after}"
    );
}

#[test]
fn a_list_at_the_bottom_stays_there_while_it_grows() {
    let mut h = harness_state((420.0, 360.0), state(60), |ui, s: &mut S| {
        s.list.stick_to_bottom = true;
        show(ui, s);
    });
    h.run_steps(40);
    let last = *h.state().keys.last().unwrap();
    assert!(
        h.state().seen.iter().any(|(k, _)| *k == last),
        "starts at the bottom: off {} total {} seen {:?}",
        h.state().list.offset(),
        h.state().list.total_height(),
        h.state().seen
    );
    let next = last + 1;
    h.state_mut().keys.extend(next..next + 10);
    h.run_steps(40);
    let last = *h.state().keys.last().unwrap();
    assert!(
        h.state().seen.iter().any(|(k, _)| *k == last),
        "still at the bottom after growing: {:?}",
        h.state().seen
    );
}
