//! poseFrames.int.test.ts: a pose → a sheet column, by arithmetic. (The sweep against the pixel
//! reference needs decoded sheets; the golden table recorded from the TypeScript covers it.)

use pa_sim::sprites::character_spec::*;
use pa_sim::sprites::pose_frames::*;
use pa_sim::types::Direction;

fn spec(frame_w: u32, frame_h: u32, tracks: &[(&str, u32, TrackPlay)]) -> CharacterSpec {
    CharacterSpec {
        frame_w,
        frame_h,
        tracks: tracks
            .iter()
            .map(|(n, f, p)| CharacterTrack {
                name: (*n).into(),
                frames: *f,
                play: *p,
            })
            .collect(),
    }
}

fn cols(s: &CharacterSpec, pose: &str, available: u32) -> Vec<u32> {
    (0..pose_playback_length(Some(s), pose, available) as i64)
        .map(|f| pose_frame(Some(s), pose, f, available).col)
        .collect()
}

use TrackPlay::{Loop, Pingpong};

/// The synthesized seated pose points at the stand column and says so.
#[test]
fn the_synthesized_seated_pose_points_at_the_stand_column_and_says_so() {
    let def = default_character_spec();
    assert!(!def.tracks.iter().any(|t| t.name == "sit"));
    let got = pose_frame(Some(&def), "sit", 3, 7);
    assert!(got.synth_sit);
    assert_eq!(got.col, stand_column(&def));
    let mut with_sit = def.clone();
    with_sit.tracks.push(CharacterTrack {
        name: "sit".into(),
        frames: 2,
        play: Loop,
    });
    assert!(!pose_frame(Some(&with_sit), "sit", 0, 12).synth_sit);
}

/// A spec claiming more columns than the sheet has falls back instead of drawing a gap.
#[test]
fn a_spec_claiming_more_columns_than_the_sheet_has_falls_back_instead_of_drawing_a_gap() {
    let s = spec(16, 32, &[("walk", 3, Pingpong), ("typing", 4, Loop)]);
    let got = pose_frame(Some(&s), "typing", 0, 3);
    assert_eq!(got.col, stand_column(&s));
    assert!(!got.synth_sit);
}

/// A pet track can be APPENDED without moving the columns that already exist.
#[test]
fn a_pet_track_can_be_appended_without_moving_the_columns_that_already_exist() {
    let pet = pet_sprite_spec();
    assert_eq!(cols(&pet, "walk", 8), [0, 1, 2, 1]);
    assert_eq!(cols(&pet, "sit", 8), [3, 4]);
    assert_eq!(cols(&pet, "idle", 8), [5]);
    assert_eq!(cols(&pet, "talk", 8), [6, 7]);
    assert_eq!(cols(&pet, "drink", 8), [5], "an unanswered pose falls back to idle");
    let mut with_drink = pet.clone();
    with_drink.tracks.push(CharacterTrack {
        name: "drink".into(),
        frames: 2,
        play: Loop,
    });
    assert_eq!(cols(&with_drink, "drink", 10), [8, 9]);
    for pose in ["walk", "sit", "idle", "talk"] {
        assert_eq!(
            cols(&with_drink, pose, 10),
            cols(&pet, pose, 8),
            "appending a track moved {pose}"
        );
    }
    assert_eq!(
        cols(&pet, "talk", 6),
        [5],
        "a six-column sheet must fall back, not draw a gap"
    );
    assert_eq!(cols(&pet, "walk", 6), [0, 1, 2, 1]);
}

/// Ping-pong turns three drawn steps into a four-step cycle.
#[test]
fn ping_pong_turns_three_drawn_steps_into_a_four_step_cycle() {
    let s = spec(16, 32, &[("walk", 3, Pingpong)]);
    let got: Vec<u32> = (0..5).map(|f| pose_frame(Some(&s), "walk", f, 3).col).collect();
    assert_eq!(got, [0, 1, 2, 1, 0]);
}

/// A facing is not a row number — the mapping is stated, not assumed.
#[test]
fn a_facing_is_not_a_row_number_the_mapping_is_stated_not_assumed() {
    assert_eq!(sheet_row_for_dir(Direction::Down), 0);
    assert_eq!(sheet_row_for_dir(Direction::Up), 1);
    assert_eq!(sheet_row_for_dir(Direction::Right), 2);
    assert_eq!(sheet_row_for_dir(Direction::Left), 3);
    assert_ne!(sheet_row_for_dir(Direction::Up), Direction::Up as u32);
    assert_ne!(sheet_row_for_dir(Direction::Left), Direction::Left as u32);
}

/// A pose with no art of its own borrows it, and every resolver borrows the same.
#[test]
fn a_pose_with_no_art_of_its_own_borrows_it_and_every_resolver_borrows_the_same() {
    assert_eq!(pose_chain("drink"), ["drink", "coffee", "idle"]);
    assert_eq!(pose_chain("feed"), ["feed", "drink", "coffee", "idle"]);
    assert_eq!(pose_chain("idle"), ["idle"]);
    assert_eq!(pose_chain("walk"), ["walk", "idle"]);
    let with_coffee = spec(16, 32, &[("walk", 3, Pingpong), ("coffee", 2, Loop)]);
    assert_eq!(cols(&with_coffee, "coffee", 5), [3, 4]);
    assert_eq!(cols(&with_coffee, "drink", 5), [3, 4]);
    assert_eq!(cols(&with_coffee, "feed", 5), [3, 4]);
    let walk_only = spec(16, 32, &[("walk", 3, Pingpong)]);
    assert_eq!(cols(&walk_only, "feed", 3), [stand_column(&walk_only)]);
}

/// The borrow table has no cycles.
#[test]
fn the_borrow_table_has_no_cycles() {
    for (start, _) in POSE_FALLBACK {
        let mut seen: Vec<&str> = Vec::new();
        let mut at = Some(start);
        while let Some(a) = at {
            assert!(!seen.contains(&a), "POSE_FALLBACK cycles: {seen:?} → {a}");
            seen.push(a);
            at = POSE_FALLBACK.iter().find(|(p, _)| *p == a).map(|(_, f)| *f);
        }
    }
}
