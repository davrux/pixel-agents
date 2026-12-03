//! talkingObject.int.test.ts (engine half): placements that speak — the hour on the Berlin clock,
//! and quotes from a shuffled deck on each piece's own 20-60 minute wait. (The quote-file parser,
//! the admin route behind talkingQuotes.int.test.ts and the PNG check are the server's.)

mod support;

use std::sync::{Arc, Mutex};

use pa_sim::engine::talking_objects::*;
use pa_sim::layout::furniture_catalog::is_click_action;
use pa_sim::layout::layout_serializer::empty_zone_map;
use pa_sim::rng::Rng;
use pa_sim::{CatalogEntry, FurnitureCatalog, OfficeState};
use pa_world::layout::{Action, PlacedFurniture};
use support::catalog;

const DAY: f64 = 1_787_270_400_000.0; // Date.UTC(2026, 7, 21)

/// Berlin wall-clock time on 2026-08-21 (CEST, UTC+2).
fn at(h: i32, m: i32, s: i32) -> f64 {
    DAY + (((h - 2) * 3600 + m * 60 + s) * 1000) as f64
}

const COLS: i32 = 20;
const ROWS: i32 = 12;

fn piece(uid: &str, col: i32, row: i32, action: Option<Action>) -> PlacedFurniture {
    PlacedFurniture {
        uid: uid.into(),
        id: format!("TEST_{uid}"),
        col,
        row,
        action,
        ..Default::default()
    }
}

fn talk() -> Option<Action> {
    Some(Action::TalkingObject)
}

fn said(col: i32, row: i32, text: &str, from: &str) -> SpokenLine {
    SpokenLine {
        col,
        row,
        text: text.into(),
        from: from.into(),
    }
}

fn said_d(col: i32, row: i32, text: &str) -> SpokenLine {
    said(col, row, text, "Talking object")
}

fn world_with(furniture: Vec<PlacedFurniture>, cat: Arc<FurnitureCatalog>) -> OfficeState {
    let mut layout = empty_zone_map(COLS, ROWS);
    layout.furniture = furniture;
    OfficeState::new(Some(layout), cat, 1)
}

fn world(furniture: Vec<PlacedFurniture>) -> OfficeState {
    world_with(furniture, catalog())
}

/// `scripted(...values)`: each value once, the last one forever.
fn scripted(values: &[f64]) -> Rng {
    let v = values.to_vec();
    let i = Arc::new(Mutex::new(0usize));
    Rng::from_fn(move || {
        let mut n = i.lock().unwrap();
        let out = v[(*n).min(v.len() - 1)];
        *n += 1;
        out
    })
}

const POOL: [&str; 3] = ["First line.", "Second line.", "Third line."];

fn pool() -> Vec<String> {
    POOL.iter().map(|s| (*s).to_owned()).collect()
}

/// The whale carries the talkingObject action, so placing it is all a mapper does.
#[test]
fn the_whale_carries_the_talking_object_action_so_placing_it_is_all_a_mapper_does() {
    let cat = catalog();
    let w = cat
        .get("TALKING_WHALE")
        .expect("TALKING_WHALE is in no furniture tileset");
    assert_eq!(w.action, Some(Action::TalkingObject));
    assert_eq!(w.label, "Talking Whale");
    assert_eq!(w.background_tiles, 2);
    assert_eq!((w.footprint_w, w.footprint_h), (3, 3));
    assert_eq!((w.footprint_w * 16) as f64, w.width);
    assert_eq!((w.footprint_h * 16) as f64, w.height);
}

/// The hour is shouted in German, twice, 24-hour and no minutes.
#[test]
fn the_hour_is_shouted_in_german_twice_24_hour_and_no_minutes() {
    assert_eq!(ANNOUNCE_TIMEZONE, "Europe/Berlin");
    assert_eq!(hour_text(at(9, 0, 0)), "9 UHR, 9 UHR !!!");
    assert_eq!(hour_text(at(9, 59, 59)), "9 UHR, 9 UHR !!!");
    assert_eq!(hour_text(at(14, 30, 0)), "14 UHR, 14 UHR !!!");
    assert_eq!(hour_text(at(0, 5, 0)), "0 UHR, 0 UHR !!!");
    assert_eq!(hour_text(at(21, 0, 0)), "21 UHR, 21 UHR !!!");
    assert!(!hour_text(at(9, 0, 0)).contains(':'));
    assert_eq!(hour_text(at(7, 0, 0)), "7 UHR, 7 UHR !!!");
}

/// Every moment inside one hour has one stamp, and the next hour has another.
#[test]
fn every_moment_inside_one_hour_has_one_stamp_and_the_next_hour_has_another() {
    assert_eq!(hour_stamp(at(9, 0, 0)), hour_stamp(at(9, 59, 59)));
    assert_ne!(hour_stamp(at(9, 59, 59)), hour_stamp(at(10, 0, 0)));
    assert_eq!(hour_stamp(at(9, 30, 0)), 2026082109);
    assert_eq!(
        hour_stamp(at(0, 0, 0)),
        2026082100,
        "midnight in Berlin, 22:00 UTC the day before"
    );
}

/// The announcement reads Berlin whatever the server runs on (no TZ is consulted at all).
#[test]
fn the_announcement_reads_berlin_hardcoded_whatever_the_server_runs_on() {
    assert_eq!(hour_text(1_768_465_800_000.0), "9 UHR, 9 UHR !!!", "CET");
    assert_eq!(hour_text(1_784_104_200_000.0), "10 UHR, 10 UHR !!!", "CEST");
    assert_eq!(hour_text(1_784_066_400_000.0), "0 UHR, 0 UHR !!!", "midnight in Berlin");
    assert_eq!(hour_stamp(1_784_104_200_000.0), 2026071510);
}

/// The first tick adopts the hour instead of announcing it.
#[test]
fn the_first_tick_adopts_the_hour_instead_of_announcing_it() {
    let (due, stamp) = announce_due(at(9, 5, 0), None);
    assert!(!due);
    assert_eq!(stamp, hour_stamp(at(9, 0, 0)));
    assert!(announce_due(at(10, 0, 1), Some(stamp)).0);
}

/// The hour is announced on the boundary and not again inside it.
#[test]
fn the_hour_is_announced_on_the_boundary_and_not_again_inside_it() {
    let mut stamp = None;
    let mut fired = Vec::new();
    for t in [
        at(8, 59, 58),
        at(8, 59, 59),
        at(9, 0, 0),
        at(9, 0, 1),
        at(9, 30, 0),
        at(10, 0, 0),
    ] {
        let (due, next) = announce_due(t, stamp);
        stamp = Some(next);
        if due {
            fired.push(hour_text(t));
        }
    }
    assert_eq!(fired, ["9 UHR, 9 UHR !!!", "10 UHR, 10 UHR !!!"]);
}

/// A talking object says the hour, once, when the hour turns.
#[test]
fn a_talking_object_says_the_hour_once_when_the_hour_turns() {
    let mut os = world(vec![piece("whale", 5, 5, talk())]);
    os.update(0.05, at(8, 59, 59));
    assert_eq!(os.take_spoken_lines(), vec![], "the first tick adopts the hour");
    os.update(0.05, at(9, 0, 0));
    assert_eq!(os.take_spoken_lines(), vec![said_d(5, 5, "9 UHR, 9 UHR !!!")]);
    for t in [at(9, 0, 1), at(9, 15, 0), at(9, 59, 59)] {
        os.update(0.05, t);
    }
    assert_eq!(os.take_spoken_lines(), vec![]);
    os.update(0.05, at(10, 0, 0));
    assert_eq!(os.take_spoken_lines(), vec![said_d(5, 5, "10 UHR, 10 UHR !!!")]);
}

/// Every talking object in the zone says it, and nothing else says anything.
#[test]
fn every_talking_object_in_the_zone_says_it_and_nothing_else_says_anything() {
    let mut os = world(vec![
        piece("whale", 5, 5, talk()),
        piece("other", 12, 3, talk()),
        piece("kiosk", 8, 8, Some(Action::MeetingManager)),
        piece("bin", 2, 2, None),
    ]);
    os.update(0.05, at(8, 59, 59));
    os.update(0.05, at(9, 0, 0));
    assert_eq!(
        os.take_spoken_lines(),
        vec![said_d(5, 5, "9 UHR, 9 UHR !!!"), said_d(12, 3, "9 UHR, 9 UHR !!!")]
    );
}

/// Reading the lines empties them, so the room cannot broadcast one twice.
#[test]
fn reading_the_lines_empties_them_so_the_room_cannot_broadcast_one_twice() {
    let mut os = world(vec![piece("whale", 5, 5, talk())]);
    os.update(0.05, at(8, 59, 59));
    os.update(0.05, at(9, 0, 0));
    assert_eq!(os.take_spoken_lines().len(), 1);
    assert!(os.take_spoken_lines().is_empty());
}

/// A zone with nothing that talks never speaks, whatever the clock does.
#[test]
fn a_zone_with_nothing_that_talks_never_speaks_whatever_the_clock_does() {
    let mut os = world(vec![piece("kiosk", 8, 8, Some(Action::MeetingManager))]);
    for t in [at(8, 59, 59), at(9, 0, 0), at(10, 0, 0), at(11, 0, 0)] {
        os.update(0.05, t);
    }
    assert!(os.take_spoken_lines().is_empty());
}

/// A click reaches every action except the two that are not clicks.
#[test]
fn a_click_reaches_every_action_except_the_two_that_are_not_clicks() {
    assert!(is_click_action(Some(&Action::MeetingManager)));
    assert!(is_click_action(Some(&Action::Arcade)));
    assert!(is_click_action(Some(&Action::Iframe {
        url: "https://example.com".into()
    })));
    assert!(!is_click_action(Some(&Action::Appliance {
        pose: pa_world::layout::ApplianceKind::Coffee
    })));
    assert!(!is_click_action(Some(&Action::TalkingObject)));
    assert!(!is_click_action(None));
}

/// Walking up to a talking object is refused, while its neighbour still works.
#[test]
fn walking_up_to_a_talking_object_is_refused_while_its_neighbour_still_works() {
    let mut os = world(vec![
        piece("whale", 5, 5, talk()),
        piece("kiosk", 8, 5, Some(Action::MeetingManager)),
    ]);
    let id = os.add_player(
        Some("char_0"),
        Some("Tester"),
        Some(pa_sim::types::Tile::new(6, 6)),
        None,
    );
    assert!(
        os.walk_player_to_action(id, 8, 5),
        "the kiosk beside it is still a click action"
    );
    assert!(os.take_pending_action_arrivals().is_empty(), "it walks there first");
    assert!(!os.walk_player_to_action(id, 5, 5), "the whale is not walked up to");
    assert!(os.take_pending_action_arrivals().is_empty());
}

/// Every wait is between 20 and 60 minutes, at both ends of the roll.
#[test]
fn every_wait_is_between_20_and_60_minutes_at_both_ends_of_the_roll() {
    assert_eq!(QUOTE_MIN_MS, 20.0 * 60_000.0);
    assert_eq!(QUOTE_MAX_MS, 60.0 * 60_000.0);
    assert_eq!(quote_delay_ms(0.0), QUOTE_MIN_MS);
    assert_eq!(quote_delay_ms(1.0), QUOTE_MAX_MS);
    assert_eq!(quote_delay_ms(0.5), 40.0 * 60_000.0);
    for i in 0..=1000 {
        let d = quote_delay_ms(i as f64 / 1000.0);
        assert!((QUOTE_MIN_MS..=QUOTE_MAX_MS).contains(&d));
    }
    assert_eq!(quote_delay_ms(-1.0), QUOTE_MIN_MS);
    assert_eq!(quote_delay_ms(7.0), QUOTE_MAX_MS);
}

/// The deck says every line once before any line comes twice.
#[test]
fn the_deck_says_every_line_once_before_any_line_comes_twice() {
    let p: Vec<String> = ["one", "two", "three", "four", "five"].map(String::from).to_vec();
    let mut rng = Rng::seeded(5);
    let mut deck = QuoteDeck::new(&p, &mut rng);
    for pass in 0..40 {
        let mut got: Vec<String> = (0..p.len()).map(|_| deck.draw(&mut rng).unwrap()).collect();
        got.sort();
        let mut want = p.clone();
        want.sort();
        assert_eq!(got, want, "pass {pass}");
    }
    assert_eq!(QuoteDeck::new(&[], &mut rng).draw(&mut rng), None);
}

/// The seam between two passes never repeats a line, and it costs one roll, not a reshuffle.
#[test]
fn the_seam_between_two_passes_never_repeats_a_line_and_it_costs_one_roll_not_a_reshuffle() {
    let mut r = scripted(&[0.0]);
    let mut two = QuoteDeck::new(&["x".into(), "y".into()], &mut r);
    let got: Vec<String> = (0..4).map(|_| two.draw(&mut r).unwrap()).collect();
    assert_eq!(got, ["x", "y", "x", "y"]);
    let mut r = scripted(&[0.0, 0.0, 0.99, 0.0, 0.0]);
    let mut deck = QuoteDeck::new(&["a".into(), "b".into(), "c".into()], &mut r);
    let first: Vec<String> = (0..3).map(|_| deck.draw(&mut r).unwrap()).collect();
    assert_eq!(first, ["a", "b", "c"]);
    assert_eq!(
        deck.draw(&mut r).as_deref(),
        Some("b"),
        "the colliding first card was swapped down"
    );
    let mut rest = vec![deck.draw(&mut r).unwrap(), deck.draw(&mut r).unwrap()];
    rest.sort();
    assert_eq!(rest, ["a", "c"]);
}

/// Over many passes with a real die, the seam never repeats (and a pool of one has no choice).
#[test]
fn over_many_passes_with_a_real_die_the_seam_never_repeats() {
    let p: Vec<String> = (1..=7).map(|i| i.to_string()).collect();
    let mut rng = Rng::seeded(11);
    let mut deck = QuoteDeck::new(&p, &mut rng);
    let mut prev = deck.draw(&mut rng);
    for i in 1..7 * 500 {
        let cur = deck.draw(&mut rng);
        assert_ne!(cur, prev, "draw {i} repeated");
        prev = cur;
    }
    let mut one = QuoteDeck::new(&["only".into()], &mut rng);
    for _ in 0..3 {
        assert_eq!(one.draw(&mut rng).as_deref(), Some("only"));
    }
}

/// The shuffle is a permutation, the identity on an all-zero die, and never indexes past the end.
#[test]
fn the_shuffle_is_a_permutation_is_the_identity_on_an_all_zero_die() {
    let p = ["one", "two", "three", "four"];
    assert_eq!(shuffled(&p, &mut Rng::constant(0.0)), p);
    let mut ones = shuffled(&p, &mut Rng::constant(1.0));
    ones.sort();
    let mut sorted = p;
    sorted.sort();
    assert_eq!(ones, sorted);
    let mut seen = vec![std::collections::HashSet::new(); p.len()];
    let mut rng = Rng::seeded(2);
    for _ in 0..2000 {
        for (i, q) in shuffled(&p, &mut rng).into_iter().enumerate() {
            seen[i].insert(q);
        }
    }
    assert!(
        seen.iter().all(|s| s.len() == p.len()),
        "every line reaches every position"
    );
}

/// A quote comes at the end of the wait, not before, and then the wait starts over.
#[test]
fn a_quote_comes_at_the_end_of_the_wait_not_before_and_then_the_wait_starts_over() {
    let mut os = world(vec![piece("whale", 5, 5, talk())]);
    os.set_quotes(&pool(), Some(scripted(&[0.0])));
    os.update(0.05, at(9, 0, 30));
    assert!(os.take_spoken_lines().is_empty());
    os.update(0.05, at(9, 20, 29));
    assert!(os.take_spoken_lines().is_empty(), "one second short of 20 minutes");
    os.update(0.05, at(9, 20, 30));
    assert_eq!(os.take_spoken_lines(), vec![said_d(5, 5, "First line.")]);
    os.update(0.05, at(9, 20, 31));
    assert!(os.take_spoken_lines().is_empty());
    os.update(0.05, at(9, 40, 30));
    assert_eq!(os.take_spoken_lines(), vec![said_d(5, 5, "Second line.")]);
}

/// A whale with no quotes still tells the time, and says nothing else ever.
#[test]
fn a_whale_with_no_quotes_still_tells_the_time_and_says_nothing_else_ever() {
    let mut os = world(vec![piece("whale", 5, 5, talk())]);
    os.update(0.05, at(9, 0, 0));
    for t in [at(9, 20, 0), at(9, 40, 0), at(9, 59, 59)] {
        os.update(0.05, t);
    }
    assert!(os.take_spoken_lines().is_empty());
    os.update(0.05, at(10, 0, 0));
    assert_eq!(os.take_spoken_lines(), vec![said_d(5, 5, "10 UHR, 10 UHR !!!")]);
}

/// The two clocks are independent: a quote due on the hour is still said.
#[test]
fn the_two_clocks_are_independent_a_quote_due_on_the_hour_is_still_said() {
    let mut os = world(vec![piece("whale", 5, 5, talk())]);
    os.set_quotes(&pool(), Some(scripted(&[0.0])));
    os.update(0.05, at(9, 40, 0));
    assert!(os.take_spoken_lines().is_empty());
    os.update(0.05, at(10, 0, 0));
    assert_eq!(
        os.take_spoken_lines(),
        vec![said_d(5, 5, "10 UHR, 10 UHR !!!"), said_d(5, 5, "First line.")]
    );
    os.update(0.05, at(10, 0, 1));
    assert!(os.take_spoken_lines().is_empty());
    os.update(0.05, at(10, 20, 0));
    assert_eq!(os.take_spoken_lines(), vec![said_d(5, 5, "Second line.")]);
}

/// Two talking objects drift apart instead of chanting in unison.
#[test]
fn two_talking_objects_drift_apart_instead_of_chanting_in_unison() {
    let mut os = world(vec![piece("a", 5, 5, talk()), piece("b", 12, 3, talk())]);
    os.set_quotes(&pool(), Some(scripted(&[0.0, 0.0, 0.0, 1.0, 0.0])));
    os.update(0.05, at(9, 0, 0));
    os.update(0.05, at(9, 20, 0));
    assert_eq!(
        os.take_spoken_lines(),
        vec![said_d(5, 5, "First line.")],
        "only the first is due"
    );
    os.update(0.05, at(10, 0, 0));
    assert!(
        os.take_spoken_lines().iter().any(|l| l.col == 12 && l.row == 3),
        "the second speaks an hour in"
    );
}

/// A whale that leaves the map is forgotten, and a new one starts a fresh wait.
#[test]
fn a_whale_that_leaves_the_map_is_forgotten_and_a_new_one_starts_a_fresh_wait() {
    let mut os = world(vec![piece("whale", 5, 5, talk())]);
    os.set_quotes(&pool(), Some(scripted(&[0.0])));
    os.update(0.05, at(9, 0, 0));
    os.rebuild_from_layout(empty_zone_map(COLS, ROWS), None);
    os.update(0.05, at(12, 0, 0));
    assert!(os.take_spoken_lines().is_empty());
    let mut l = empty_zone_map(COLS, ROWS);
    l.furniture = vec![piece("whale", 5, 5, talk())];
    os.rebuild_from_layout(l, None);
    os.update(0.05, at(12, 0, 1));
    assert!(os.take_spoken_lines().is_empty(), "not overdue: the wait starts now");
    os.update(0.05, at(12, 20, 1));
    assert_eq!(os.take_spoken_lines(), vec![said_d(5, 5, "First line.")]);
}

/// With a real die, the wait is never shorter than 20 minutes and never longer than 60.
#[test]
fn with_a_real_die_the_wait_is_never_shorter_than_20_minutes_and_never_longer_than_60() {
    let cat = catalog();
    let mut s = QuoteSchedule::new(Rng::seeded(9));
    s.set_quotes(&pool(), None);
    let talkers = vec![piece("whale", 5, 5, talk())];
    let mut t = at(9, 0, 0);
    let mut gaps = Vec::new();
    for n in 0..200 {
        let mut waited = 0.0;
        loop {
            t += 60_000.0;
            waited += 60_000.0;
            if !s.chimes(&talkers, t, &cat).is_empty() {
                break;
            }
            assert!(waited <= QUOTE_MAX_MS, "a whale went quiet");
        }
        if n > 0 {
            gaps.push(waited);
        }
    }
    assert_eq!(gaps.len(), 199);
    for g in &gaps {
        assert!(*g > QUOTE_MIN_MS - 60_001.0 && *g <= QUOTE_MAX_MS, "{g}");
    }
    let spread: std::collections::HashSet<u64> = gaps.iter().map(|g| *g as u64).collect();
    assert!(spread.len() > 10, "the die is stuck: {} distinct waits", spread.len());
}

fn entry(id: &str, label: &str) -> CatalogEntry {
    serde_json::from_value(
        serde_json::json!({ "id": id, "label": label, "footprintW": 1, "footprintH": 1, "width": 16, "height": 16 }),
    )
    .unwrap()
}

/// A spoken line is attributed: the placement name first, then the label.
#[test]
fn a_spoken_line_is_attributed_the_placement_name_first_then_the_label() {
    let cat = FurnitureCatalog::from_entries(vec![entry("STATUE", "Stone Whale")]);
    let base = PlacedFurniture {
        uid: "u".into(),
        id: "STATUE".into(),
        ..Default::default()
    };
    assert_eq!(speaker_name(&base, &cat), "Stone Whale");
    let named = PlacedFurniture {
        name: Some("  Wally  ".into()),
        ..base.clone()
    };
    assert_eq!(speaker_name(&named, &cat), "Wally", "trimmed, and it wins");
    let none = PlacedFurniture {
        id: "NO_SUCH_ART".into(),
        ..base
    };
    assert_eq!(speaker_name(&none, &cat), "Talking object");
}

/// The hour and the quote are attributed the same way, through the engine.
#[test]
fn the_hour_and_the_quote_are_attributed_the_same_way_through_the_engine() {
    let cat = Arc::new(FurnitureCatalog::from_entries(vec![entry(
        "TEST_whale",
        "Talking Whale",
    )]));
    let mut os = world_with(vec![piece("whale", 5, 5, talk())], cat);
    os.set_quotes(&pool(), Some(scripted(&[0.0])));
    os.update(0.05, at(9, 40, 0));
    os.update(0.05, at(10, 0, 0));
    assert_eq!(
        os.take_spoken_lines(),
        vec![
            said(5, 5, "10 UHR, 10 UHR !!!", "Talking Whale"),
            said(5, 5, "First line.", "Talking Whale")
        ]
    );
    os.update(0.05, at(10, 20, 0));
    assert_eq!(
        os.take_spoken_lines(),
        vec![said(5, 5, "Second line.", "Talking Whale")]
    );
}

/// A spoken line points at a cell the map really has a placement on.
#[test]
fn a_spoken_line_points_at_a_cell_the_map_really_has_a_placement_on() {
    let layout = support::layout("uponu");
    let talkers: Vec<PlacedFurniture> = layout
        .furniture
        .iter()
        .filter(|f| f.id == "TALKING_WHALE")
        .map(|f| PlacedFurniture {
            action: talk(),
            ..f.clone()
        })
        .collect();
    assert!(!talkers.is_empty(), "uponu carries no talking whale any more");
    let lines = hour_chimes(&talkers, 1_789_714_800_000.0, &catalog());
    assert_eq!(lines.len(), talkers.len());
    for line in lines {
        let at = layout
            .furniture
            .iter()
            .find(|f| f.col == line.col && f.row == line.row)
            .expect("a placement");
        assert_eq!(at.id, "TALKING_WHALE");
    }
}
