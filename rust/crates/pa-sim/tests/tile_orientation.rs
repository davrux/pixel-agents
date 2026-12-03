//! tileOrientation.int.test.ts: Tiled's eight orientations, and what a turn does to a box.

use pa_sim::tile_orientation::*;

const CORNERS: [(f64, f64); 4] = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)];

fn tiled(bits: u8, (x, y): (f64, f64)) -> (f64, f64) {
    let (mut u, mut v) = (x, y);
    if bits & ORIENT_D != 0 {
        (u, v) = (v, u);
    }
    if bits & ORIENT_H != 0 {
        u = 1.0 - u;
    }
    if bits & ORIENT_V != 0 {
        v = 1.0 - v;
    }
    (u, v)
}

fn rendered(bits: u8, (x, y): (f64, f64)) -> (f64, f64) {
    let o = cell_orientation(bits);
    let mut u = if o.flip_x { 1.0 - x } else { x };
    let mut v = if o.flip_y { 1.0 - y } else { y };
    let mut turned = 0;
    while turned < o.angle {
        (u, v) = (1.0 - v, u); // 90° clockwise
        turned += 90;
    }
    (u, v)
}

/// Every one of Tiled's eight orientations is drawn the way Tiled shows it.
#[test]
fn every_one_of_tileds_eight_orientations_is_drawn_the_way_tiled_shows_it() {
    for bits in 0..=ORIENT_MASK {
        for c in CORNERS {
            assert_eq!(rendered(bits, c), tiled(bits, c), "bits {bits}: corner {c:?}");
        }
    }
}

/// The four diagonal states are the only ones that need a rotation.
#[test]
fn the_four_diagonal_states_are_the_only_ones_that_need_a_rotation() {
    for bits in 0..=ORIENT_MASK {
        assert_eq!(cell_orientation(bits).angle != 0, bits & ORIENT_D != 0, "bits {bits}");
    }
}

/// The eight orientations are all different.
#[test]
fn the_eight_orientations_are_all_different_no_entry_is_a_duplicate_of_another() {
    let shapes: std::collections::HashSet<String> = (0..=ORIENT_MASK)
        .map(|b| format!("{:?}", CORNERS.map(|c| rendered(b, c))))
        .collect();
    assert_eq!(shapes.len(), 8);
}

/// A mask from an untrusted layout cannot ask for a ninth orientation.
#[test]
fn a_mask_from_an_untrusted_layout_cannot_ask_for_a_ninth_orientation() {
    for bogus in [8u8, 64, 255, 0x7f] {
        assert!([0, 90, 270].contains(&cell_orientation(bogus).angle), "mask {bogus}");
    }
    assert_eq!(cell_orientation(0).angle, 0);
}

/// A quarter turn is an exact swap — no float drift, no extra cell.
#[test]
fn a_quarter_turn_is_an_exact_swap_no_float_drift_no_extra_cell() {
    for a in [90.0, 270.0, -90.0, 450.0] {
        assert_eq!(turned_extent(32.0, 16.0, Some(a)), (16.0, 32.0), "{a}");
    }
    for a in [0.0, 180.0, 360.0, -180.0] {
        assert_eq!(turned_extent(32.0, 16.0, Some(a)), (32.0, 16.0), "{a}");
    }
    assert_eq!(turned_extent(32.0, 16.0, None), (32.0, 16.0));
}

/// A free angle gets the rectangle around it, in whole pixels.
#[test]
fn a_free_angle_gets_the_rectangle_around_it_in_whole_pixels() {
    assert_eq!(turned_extent(32.0, 16.0, Some(37.0)), (35.0, 32.0));
    assert_eq!(
        turned_extent(32.0, 16.0, Some(37.0)),
        turned_extent(32.0, 16.0, Some(217.0))
    );
    assert_eq!(
        turned_extent(16.0, 16.0, Some(45.0)),
        turned_extent(16.0, 16.0, Some(135.0))
    );
    assert_eq!(turned_extent(16.0, 16.0, Some(45.0)), (23.0, 23.0));
}

/// quarterTurnsOf answers None only for an angle cells cannot express.
#[test]
fn quarter_turns_of_answers_null_only_for_an_angle_cells_cannot_express() {
    assert_eq!(quarter_turns_of(Some(0.0)), Some(0));
    assert_eq!(quarter_turns_of(Some(90.0)), Some(1));
    assert_eq!(quarter_turns_of(Some(180.0)), Some(2));
    assert_eq!(quarter_turns_of(Some(270.0)), Some(3));
    assert_eq!(quarter_turns_of(Some(-90.0)), Some(3));
    assert_eq!(quarter_turns_of(Some(450.0)), Some(1));
    assert_eq!(quarter_turns_of(Some(37.0)), None);
    assert_eq!(quarter_turns_of(Some(322.883756654971)), None);
    assert_eq!(quarter_turns_of(Some(f64::NAN)), None);
}
