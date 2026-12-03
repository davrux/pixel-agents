//! playerResume.int.test.ts (engine half): a returning viewer resumes where they were — the same
//! three facts the renderer draws from, re-claimed through the one-occupant rule.

use std::sync::Arc;

use pa_sim::engine::characters::get_character_pose;
use pa_sim::layout::layout_serializer::empty_zone_map;
use pa_sim::tool_utils::ProviderCapabilities;
use pa_sim::types::*;
use pa_sim::{CatalogEntry, FurnitureCatalog, OfficeState};
use pa_world::layout::{Action, PlacedFurniture};

const CHAIR: (i32, i32) = (3, 3);
const MACHINE: (i32, i32) = (6, 6);

fn entry(id: &str) -> CatalogEntry {
    serde_json::from_value(
        serde_json::json!({ "id": id, "label": id, "footprintW": 1, "footprintH": 1, "width": 16, "height": 16 }),
    )
    .unwrap()
}

fn world() -> OfficeState {
    let mut chair = entry("chair");
    chair.can_sit_on = true;
    chair.sit_facing = Some(Direction::Up);
    let mut machine = entry("machine");
    machine.action = Some(Action::Appliance {
        pose: ApplianceKind::Coffee,
    });
    let cat = Arc::new(FurnitureCatalog::from_entries(vec![chair, machine]));
    let mut layout = empty_zone_map(12, 12);
    let pf = |uid: &str, id: &str, (col, row): (i32, i32)| PlacedFurniture {
        uid: uid.into(),
        id: id.into(),
        col,
        row,
        ..Default::default()
    };
    layout.furniture = vec![pf("chair-1", "chair", CHAIR), pf("machine-1", "machine", MACHINE)];
    OfficeState::new(Some(layout), cat, 7)
}

fn run_until(os: &mut OfficeState, done: impl Fn(&OfficeState) -> bool, what: &str) {
    for _ in 0..400 {
        if done(os) {
            break;
        }
        os.update(0.05, 0.0);
    }
    assert!(done(os), "never {what} within 20 s of simulation");
}

/// A seated player comes back to the same chair, still sitting.
#[test]
fn a_seated_player_comes_back_to_the_same_chair_still_sitting() {
    let mut os = world();
    let before = os.add_player(Some("char_0"), Some("Ann"), None, None);
    assert!(os.sit_player_at(before, CHAIR.0, CHAIR.1));
    run_until(
        &mut os,
        |os| os.get_character(before).unwrap().state == CharacterState::Sit,
        "sat down",
    );
    let spot = os.player_spot(before).unwrap();
    assert_eq!(spot.point_id.as_deref(), Some("chair-1"));
    os.remove_player(before);
    let after = os.add_player(Some("char_0"), Some("Ann"), None, None);
    os.resume_player(after, &spot);
    let ch = os.get_character(after).unwrap();
    assert_eq!((ch.tile_col, ch.tile_row), CHAIR);
    assert_eq!(ch.state, CharacterState::Sit);
    assert_eq!(ch.at_point_id.as_deref(), Some("chair-1"));
    assert_eq!(os.points["chair-1"].occupant_id, Some(after));
    for _ in 0..20 {
        os.update(0.05, 0.0);
    }
    let ch = os.get_character(after).unwrap();
    assert_eq!(ch.state, CharacterState::Sit, "stood up again on the next tick");
    assert_eq!(ch.at_point_id.as_deref(), Some("chair-1"));
}

/// A player at the coffee machine comes back holding the cup.
#[test]
fn a_player_at_the_coffee_machine_comes_back_holding_the_cup() {
    let mut os = world();
    let caps = ProviderCapabilities::default();
    let before = os.add_player(Some("char_0"), Some("Bo"), None, None);
    assert!(os.use_appliance(before, MACHINE.0, MACHINE.1));
    run_until(
        &mut os,
        |os| os.get_character(before).unwrap().at_point_id.is_some(),
        "reached the machine",
    );
    let spot = os.player_spot(before).unwrap();
    assert!(
        spot.point_id.as_deref().unwrap().starts_with("station:machine-1:"),
        "{spot:?}"
    );
    os.remove_player(before);
    let after = os.add_player(Some("char_0"), Some("Bo"), None, None);
    os.resume_player(after, &spot);
    let ch = os.get_character(after).unwrap().clone();
    assert_eq!(ch.at_point_id, spot.point_id);
    let appliance = |os: &OfficeState, ch: &Character| ch.at_point_id.as_deref().and_then(|a| os.points[a].appliance);
    assert_eq!(appliance(&os, &ch), Some(ApplianceKind::Coffee));
    assert_eq!(
        get_character_pose(&ch, appliance(&os, &ch), &caps),
        CharacterPose::Coffee
    );
    assert_eq!(
        get_character_pose(&ch, None, &caps),
        CharacterPose::Idle,
        "without the appliance it is standing"
    );
    assert_eq!(ch.at_point_timer, 0.0);
    for _ in 0..40 {
        os.update(0.05, 0.0);
    }
    let ch = os.get_character(after).unwrap();
    assert_eq!(
        os.character_pose(ch),
        CharacterPose::Coffee,
        "players hold the pose until they move"
    );
}

/// A spot on open floor resumes exactly, facing the same way.
#[test]
fn a_spot_on_open_floor_resumes_exactly_facing_the_same_way() {
    let mut os = world();
    let before = os.add_player(Some("char_0"), Some("Cy"), None, None);
    assert!(os.walk_player(before, 8, 2));
    run_until(
        &mut os,
        |os| os.get_character(before).unwrap().path.is_empty(),
        "finished walking",
    );
    let spot = os.player_spot(before).unwrap();
    assert_eq!(spot.point_id, None);
    os.remove_player(before);
    let after = os.add_player(Some("char_0"), Some("Cy"), None, None);
    os.resume_player(after, &spot);
    let ch = os.get_character(after).unwrap();
    assert_eq!((ch.tile_col, ch.tile_row), (spot.col, spot.row));
    assert_eq!(ch.dir, spot.dir);
    assert_eq!(
        ch.x,
        (spot.col * 16 + 8) as f64,
        "pixel position has to follow the tile"
    );
}

/// The sit toggle resumes as sitting, with no chair claimed.
#[test]
fn the_sit_toggle_resumes_as_sitting_with_no_chair_claimed() {
    let mut os = world();
    let before = os.add_player(Some("char_0"), Some("Di"), None, None);
    assert!(os.set_player_sit(before, true));
    let spot = os.player_spot(before).unwrap();
    assert!(spot.sit);
    assert_eq!(spot.point_id, None);
    os.remove_player(before);
    let after = os.add_player(Some("char_0"), Some("Di"), None, None);
    os.resume_player(after, &spot);
    let ch = os.get_character(after).unwrap();
    assert_eq!(ch.state, CharacterState::Sit);
    assert_eq!(ch.at_point_id, None);
}

/// A chair somebody else took stays theirs — the resume just stands.
#[test]
fn a_chair_somebody_else_took_stays_theirs_the_resume_just_stands() {
    let mut os = world();
    let first = os.add_player(Some("char_0"), Some("Ann"), None, None);
    os.sit_player_at(first, CHAIR.0, CHAIR.1);
    run_until(
        &mut os,
        |os| os.get_character(first).unwrap().state == CharacterState::Sit,
        "sat down",
    );
    let spot = os.player_spot(first).unwrap();
    let other = os.add_player(Some("char_1"), Some("Bo"), None, None);
    os.resume_player(other, &spot);
    let bo = os.get_character(other).unwrap();
    assert_eq!(bo.at_point_id, None, "the resume stole an occupied seat");
    assert_eq!(bo.state, CharacterState::Idle);
    assert_eq!(os.points["chair-1"].occupant_id, Some(first));
    assert_ne!((bo.tile_col, bo.tile_row), CHAIR);
}
