//! furnitureAnimation.int.test.ts: furniture does not travel per patch — the map carries it, the
//! client animates it, and only ON/OFF is world state.

mod support;

use pa_sim::types::*;
use support::{NOW, cat, place, world};

/// An animated piece costs the wire nothing: twenty seconds of ticks, no churn.
#[test]
fn an_animated_piece_costs_the_wire_nothing_twenty_seconds_of_ticks_no_churn() {
    assert!(
        cat().animation_frame_at("FOUNTAIN_1", 0.0).is_some(),
        "FOUNTAIN_1 must be animated"
    );
    let mut os = world(vec![place("FOUNTAIN_1", 3, 3, None)], 12, 12);
    let mut last = os.furniture_placements.clone();
    let mut churn = 0;
    for _ in 0..400 {
        os.update(1.0 / 20.0, NOW);
        if os.furniture_placements != last {
            churn += 1;
            last = os.furniture_placements.clone();
        }
    }
    assert_eq!(churn, 0, "the placement list changed while nothing happened");
    assert!(os.furniture_on_uids.is_empty());
}

/// The frames a client animates from are really there.
#[test]
fn the_frames_a_client_animates_from_are_really_there() {
    let c = cat();
    let ids: std::collections::HashSet<&str> = (0..200)
        .filter_map(|i| c.animation_frame_at("FOUNTAIN_1", (i * 20) as f64))
        .collect();
    assert!(ids.len() > 1, "FOUNTAIN_1 shows only {ids:?}");
    assert!(c.animation_frame_at("SOFA_BACK", 0.0).is_none());
}

/// Sitting down switches the monitor on — as a uid and in the engine placement — and standing up
/// switches it off.
#[test]
fn sitting_down_switches_the_monitor_on_as_a_uid_and_in_the_engine_placement() {
    let pc = place("PC_FRONT_OFF", 4, 3, None);
    let uid = pc.uid.clone();
    let mut os = world(vec![pc], 12, 12);
    os.update(1.0 / 20.0, NOW);
    assert!(os.furniture_on_uids.is_empty(), "the desk was lit with nobody at it");
    let id = os.add_player(Some("char_0"), Some("tester"), Some(Tile::new(4, 4)), None);
    {
        let ch = os.characters.get_mut(&id).unwrap();
        ch.state = CharacterState::Sit;
        ch.dir = Direction::Up;
        ch.tile_col = 4;
        ch.tile_row = 4;
    }
    os.update(1.0 / 20.0, NOW);
    assert_eq!(os.furniture_on_uids, vec![uid.clone()]);
    let placed = os.furniture_placements.iter().find(|f| f.uid == uid).unwrap();
    assert_eq!(
        placed.id, "PC_FRONT_ON_1",
        "the engine kept the OFF art while reporting the piece as on"
    );
    assert!(cat().animation_frame_at("PC_FRONT_ON_1", 0.0).is_some());
    os.characters.get_mut(&id).unwrap().state = CharacterState::Idle;
    os.update(1.0 / 20.0, NOW);
    assert!(os.furniture_on_uids.is_empty(), "standing up left the monitor on");
    assert_eq!(
        os.furniture_placements.iter().find(|f| f.uid == uid).unwrap().id,
        "PC_FRONT_OFF"
    );
}
