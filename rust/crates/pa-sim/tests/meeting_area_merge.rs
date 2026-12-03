//! meetingAreaMerge.int.test.ts: areas that agree about name and video are ONE call, even apart.

mod support;

use pa_sim::OfficeState;
use pa_sim::layout::layout_serializer::empty_zone_map;
use pa_world::layout::{Action, Layout};

const COLS: i32 = 20;
const ROWS: i32 = 12;

fn area(l: &mut Layout, col: i32, row: i32, w: i32, h: i32, name: Option<&str>, video: bool) {
    let acts = l.tile_actions.get_or_insert_with(|| vec![None; (COLS * ROWS) as usize]);
    for r in row..row + h {
        for c in col..col + w {
            acts[(r * COLS + c) as usize] = Some(Action::MeetingRoom {
                video,
                meeting_room_name: name.map(str::to_owned),
            });
        }
    }
}

fn world(build: impl FnOnce(&mut Layout)) -> OfficeState {
    let mut l = empty_zone_map(COLS, ROWS);
    build(&mut l);
    support::world_of(l)
}

/// Two areas that never touch but share a name are one call.
#[test]
fn two_areas_that_never_touch_but_share_a_name_are_one_call() {
    let os = world(|l| {
        area(l, 2, 2, 2, 2, Some("Lounge"), true);
        area(l, 14, 8, 2, 2, Some("Lounge"), true);
    });
    let left = os.meeting_area_at(2, 2).unwrap();
    let right = os.meeting_area_at(15, 9).unwrap();
    assert_eq!(left.canonical, right.canonical);
    assert_eq!(left.canonical, (2, 2), "addressed by the raster-first area");
    assert_eq!((left.slug.as_str(), right.slug.as_str()), ("lounge", "lounge"));
    assert_eq!(left.anchor, (2, 2));
    assert_eq!(right.anchor, (14, 8));
}

/// The name is matched by its slug, not character by character.
#[test]
fn the_name_is_matched_by_its_slug_not_character_by_character() {
    let os = world(|l| {
        area(l, 2, 2, 2, 2, Some("Team Lounge"), true);
        area(l, 14, 8, 2, 2, Some("  team   lounge  "), true);
    });
    let a = os.meeting_area_at(3, 3).unwrap();
    let b = os.meeting_area_at(14, 8).unwrap();
    assert_eq!(a.slug, b.slug);
    assert_eq!(a.canonical, b.canonical);
}

/// Same name but a different video setting stays a separate call.
#[test]
fn same_name_but_a_different_video_setting_stays_a_separate_call() {
    let os = world(|l| {
        area(l, 2, 2, 2, 2, Some("Lounge"), true);
        area(l, 14, 8, 2, 2, Some("Lounge"), false);
    });
    let with = os.meeting_area_at(2, 2).unwrap();
    let without = os.meeting_area_at(14, 8).unwrap();
    assert!(with.video && !without.video);
    assert_ne!(with.canonical, without.canonical);
}

/// Unnamed areas keep their own anchor as identity.
#[test]
fn unnamed_areas_keep_their_own_anchor_as_identity() {
    let os = world(|l| {
        area(l, 2, 2, 2, 2, None, true);
        area(l, 14, 8, 2, 2, Some("   "), true);
    });
    let a = os.meeting_area_at(3, 2).unwrap();
    let b = os.meeting_area_at(15, 8).unwrap();
    assert_eq!((a.slug.as_str(), b.slug.as_str()), ("", ""));
    assert_eq!(a.canonical, a.anchor);
    assert_eq!(b.canonical, b.anchor);
    assert_ne!(a.canonical, b.canonical);
}

/// A tile outside every area is not a meeting tile.
#[test]
fn a_tile_outside_every_area_is_not_a_meeting_tile() {
    let os = world(|l| area(l, 2, 2, 2, 2, Some("Lounge"), true));
    assert_eq!(os.meeting_area_at(9, 5), None);
}

/// The canonical anchor survives a layout swap.
#[test]
fn the_canonical_anchor_survives_a_layout_swap() {
    let mut os = world(|l| area(l, 2, 2, 2, 2, Some("Lounge"), true));
    assert_eq!(os.meeting_area_at(2, 2).unwrap().canonical, (2, 2));
    let mut next = empty_zone_map(COLS, ROWS);
    area(&mut next, 6, 4, 2, 2, Some("Lounge"), true);
    os.rebuild_from_layout(next, None);
    assert_eq!(os.meeting_area_at(2, 2), None);
    assert_eq!(
        os.meeting_area_at(7, 5).unwrap().canonical,
        (6, 4),
        "stale canonical anchors after a push"
    );
    assert_eq!(os.meeting_canonical_anchor("lounge", true), Some((6, 4)));
}
