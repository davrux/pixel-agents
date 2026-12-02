//! The scroll rules of the timeline (MATRIX-50/51): prepending history keeps the row the reader
//! is looking at exactly where it is; a reader at the bottom (within 24 px) stays there while rows
//! arrive; a reader in history is not yanked; sending pins; the top element asks for pages.

mod common;

use common::{App, NOW, rows, text_row};
use egui_kittest::kittest::Queryable;
use pa_matrix_timeline::{Intent, TimelineState};

fn harness(app: App) -> egui_kittest::Harness<'static, App> {
    pa_kit::testing::harness_state(egui::vec2(420.0, 480.0), app, |ui, app| app.frame(ui))
}

fn settle(h: &mut egui_kittest::Harness<'_, App>) {
    for _ in 0..30 {
        h.step();
    }
}

fn top_of(h: &egui_kittest::Harness<'_, App>, label: &str) -> Option<f32> {
    h.query_by_label(label).map(|n| n.rect().top())
}

fn gap_to_bottom(s: &TimelineState) -> f32 {
    let (viewport, total) = s.scroll_extent();
    total - s.scroll_offset() - viewport
}

#[test]
fn opens_at_the_newest_message() {
    let mut h = harness(App::new(rows(0, 80)));
    settle(&mut h);
    let s = &h.state().state;
    assert!(s.is_at_bottom(), "gap {}", gap_to_bottom(s));
    assert!(gap_to_bottom(s) < 24.0);
    assert!(top_of(&h, "message number 79").is_some());
    assert!(
        top_of(&h, "message number 0").is_none(),
        "virtualised: the first row is not built"
    );
}

#[test]
fn prepending_history_keeps_the_anchor_exactly() {
    let mut h = harness(App::new(rows(100, 60)));
    settle(&mut h);
    // Read somewhere in the middle of the history.
    let mid = h.state().state.scroll_extent().1 / 2.0;
    h.state_mut().state.scroll_to(mid);
    settle(&mut h);
    assert!(!h.state().state.is_at_bottom());
    // A row that is in view.
    let visible = (100..160)
        .find(|i| top_of(&h, &format!("message number {i}")).is_some())
        .expect("some row is visible");
    let label = format!("message number {visible}");
    let before = top_of(&h, &label).unwrap();
    // One page of older history arrives (back-pagination).
    h.state_mut().state.set_rows({
        let mut all = rows(20, 80);
        all.extend(rows(100, 60));
        all
    });
    settle(&mut h);
    let after = top_of(&h, &label).expect("the anchor row is still in view");
    assert!(
        (after - before).abs() < 0.5,
        "anchor moved {before} -> {after}"
    );
    // Twice more, as a reader paging back would.
    for from in [0usize, 0] {
        let _ = from;
    }
    h.state_mut().state.set_rows({
        let mut all = rows(0, 20);
        all.extend(rows(20, 80));
        all.extend(rows(100, 60));
        all
    });
    settle(&mut h);
    let again = top_of(&h, &label).expect("still in view");
    assert!(
        (again - before).abs() < 0.5,
        "anchor moved {before} -> {again}"
    );
    assert!(!h.state().state.is_at_bottom());
}

#[test]
fn a_reader_at_the_bottom_stays_there_while_rows_arrive() {
    let mut h = harness(App::new(rows(0, 40)));
    settle(&mut h);
    assert!(h.state().state.is_at_bottom());
    for n in 40..46 {
        h.state_mut().state.rows.push(text_row(
            n,
            "@b:x.org",
            NOW - 1000 + n as i64,
            &format!("message number {n}"),
        ));
        settle(&mut h);
        let s = &h.state().state;
        assert!(
            gap_to_bottom(s) < 24.0,
            "after row {n}: gap {}",
            gap_to_bottom(s)
        );
        assert!(s.is_at_bottom());
    }
    assert!(top_of(&h, "message number 45").is_some());
}

#[test]
fn within_24_px_of_the_bottom_still_counts_as_the_bottom() {
    let mut h = harness(App::new(rows(0, 40)));
    settle(&mut h);
    let (viewport, total) = h.state().state.scroll_extent();
    // 23 px above the end: still "at bottom", so a new row keeps it pinned.
    h.state_mut().state.scroll_to(total - viewport - 23.0);
    settle(&mut h);
    assert!(h.state().state.is_at_bottom());
    h.state_mut()
        .state
        .rows
        .push(text_row(40, "@b:x.org", NOW, "message number 40"));
    settle(&mut h);
    assert!(gap_to_bottom(&h.state().state) < 24.0);
    assert!(top_of(&h, "message number 40").is_some());
    // 60 px above is reading history: the new row does not move the view.
    let (viewport, total) = h.state().state.scroll_extent();
    h.state_mut().state.scroll_to(total - viewport - 60.0);
    settle(&mut h);
    assert!(!h.state().state.is_at_bottom());
    let off = h.state().state.scroll_offset();
    h.state_mut()
        .state
        .rows
        .push(text_row(41, "@b:x.org", NOW, "message number 41"));
    settle(&mut h);
    assert!(
        (h.state().state.scroll_offset() - off).abs() < 0.5,
        "a reader in history is not yanked"
    );
    assert!(top_of(&h, "message number 41").is_none());
}

#[test]
fn sending_pins_a_reader_in_history_to_the_bottom() {
    let mut h = harness(App::new(rows(0, 60)));
    settle(&mut h);
    h.state_mut().state.scroll_to(100.0);
    settle(&mut h);
    assert!(!h.state().state.is_at_bottom());
    h.state_mut().state.pin_to_bottom();
    h.state_mut()
        .state
        .rows
        .push(text_row(60, "@me:x.org", NOW, "message number 60"));
    settle(&mut h);
    assert!(h.state().state.is_at_bottom());
    assert!(top_of(&h, "message number 60").is_some());
}

#[test]
fn scrolling_away_cancels_an_unfulfilled_pin() {
    let mut h = harness(App::new(rows(0, 60)));
    settle(&mut h);
    h.state_mut().state.scroll_to(100.0);
    settle(&mut h);
    h.state_mut().state.pin_to_bottom();
    // The reader scrolls up before the pinned row arrives.
    h.state_mut().state.scroll_to(80.0);
    settle(&mut h);
    h.state_mut()
        .state
        .rows
        .push(text_row(60, "@me:x.org", NOW, "message number 60"));
    settle(&mut h);
    assert!(!h.state().state.is_at_bottom());
}

#[test]
fn the_top_element_asks_for_pages_only_near_the_top_and_never_after_an_error() {
    let mut h = harness(App::new(rows(0, 60)));
    settle(&mut h);
    assert!(
        !h.state().out.contains(&Intent::PaginateBack),
        "at the bottom: far from the top element"
    );
    h.state_mut().state.scroll_to(0.0);
    settle(&mut h);
    let asked = h
        .state()
        .out
        .iter()
        .filter(|i| **i == Intent::PaginateBack)
        .count();
    assert_eq!(asked, 1, "once per page, not once per frame");
    // The page is loading, then arrives and the reader is pushed away from the top.
    h.state_mut().loading = true;
    settle(&mut h);
    h.state_mut().loading = false;
    h.state_mut().state.set_rows({
        let mut all = rows(0, 200);
        all.extend(rows(200, 0));
        all
    });
    h.state_mut().out.clear();
    settle(&mut h);
    // After an error nothing is automatic.
    h.state_mut().error = "boom".into();
    h.state_mut().state.scroll_to(0.0);
    h.state_mut().out.clear();
    settle(&mut h);
    assert!(!h.state().out.contains(&Intent::PaginateBack));
    assert!(
        h.query_by_label_contains("Could not load messages. boom")
            .is_some()
    );
}

#[test]
fn top_element_texts() {
    let mut app = App::new(rows(0, 5));
    app.at_start = true;
    let mut h = harness(app);
    settle(&mut h);
    h.state_mut().state.scroll_to(0.0);
    settle(&mut h);
    assert!(h.query_by_label("Beginning of the room.").is_some());
    h.state_mut().in_thread = true;
    settle(&mut h);
    assert!(h.query_by_label("Start of this thread.").is_some());
}

#[test]
fn empty_room_and_thread() {
    let mut h = harness(App::new(vec![]));
    settle(&mut h);
    assert!(
        h.query_by_label("No messages yet \u{2014} say hello.")
            .is_some()
    );
    h.state_mut().in_thread = true;
    settle(&mut h);
    assert!(h.query_by_label("Loading this thread\u{2026}").is_some());
}

/// Rows of very different heights (one to six wrapped lines): the prepended rows' real heights
/// differ from the estimate, so the layout is corrected over several frames. The anchor must not
/// move on ANY of them, not just once things settle.
fn tall_rows(from: usize, n: usize) -> Vec<pa_matrix_model::EventVm> {
    (from..from + n)
        .map(|i| {
            let words = 3 + (i * 7) % 60;
            let body = format!("message number {i} {}", "word ".repeat(words));
            common::text_row(
                i,
                if i % 3 == 0 { "@a:x.org" } else { "@b:x.org" },
                NOW - 3_000_000 + (i as i64) * 60_000,
                body.trim_end(),
            )
        })
        .collect()
}

#[test]
fn the_anchor_does_not_move_on_any_frame_while_unmeasured_rows_are_corrected() {
    let first = 300usize;
    let mut h = harness(App::new(tall_rows(first, 80)));
    settle(&mut h);
    let mid = h.state().state.scroll_extent().1 / 2.0;
    h.state_mut().state.scroll_to(mid);
    settle(&mut h);
    let anchor = (first..first + 80)
        .find(|i| {
            h.query_all_by_label_contains(&format!("message number {i} "))
                .next()
                .is_some()
        })
        .expect("a row is in view");
    let label = format!("message number {anchor} ");
    let before = h
        .query_all_by_label_contains(&label)
        .next()
        .map(|n| n.rect().top())
        .unwrap();
    let mut start = first;
    let mut seen = 0;
    for page in 0..4 {
        let add = tall_rows(start - 60, 60);
        start -= 60;
        let mut all = add;
        all.extend(h.state().state.rows.clone());
        h.state_mut().state.set_rows(all);
        for frame in 0..12 {
            h.step();
            if let Some(n) = h.query_all_by_label_contains(&label).next() {
                let now = n.rect().top();
                seen += 1;
                assert!(
                    (now - before).abs() < 0.5,
                    "page {page} frame {frame}: anchor moved {before} -> {now}"
                );
            }
        }
    }
    assert!(seen >= 40, "the anchor was checked on {seen} frames");
    assert!(!h.state().state.is_at_bottom());
}

#[test]
fn a_pinned_reader_stays_pinned_when_the_composer_grows() {
    let mut h = harness(App::new(rows(0, 60)));
    settle(&mut h);
    assert!(h.state().state.is_at_bottom());
    for reserve in [40.0, 90.0, 140.0, 0.0] {
        h.state_mut().reserve = reserve;
        settle(&mut h);
        let s = &h.state().state;
        assert!(
            gap_to_bottom(s) < 24.0,
            "reserve {reserve}: gap {}",
            gap_to_bottom(s)
        );
        assert!(top_of(&h, "message number 59").is_some());
    }
}

#[test]
fn a_reader_in_history_stays_in_history_when_the_composer_grows() {
    let mut h = harness(App::new(rows(0, 60)));
    settle(&mut h);
    h.state_mut().state.scroll_to(700.0);
    settle(&mut h);
    let visible = (0..60)
        .find(|i| top_of(&h, &format!("message number {i}")).is_some())
        .unwrap();
    let label = format!("message number {visible}");
    let before = top_of(&h, &label).unwrap();
    h.state_mut().reserve = 100.0;
    settle(&mut h);
    let after = top_of(&h, &label).unwrap();
    assert!((after - before).abs() < 0.5, "{before} -> {after}");
}
