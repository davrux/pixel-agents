//! pawnController.int.test.ts: a pawn is a body, a controller decides where it goes.

mod support;

use pa_sim::types::*;
use support::{NOW, world};

fn fresh() -> pa_sim::OfficeState {
    world(vec![], 12, 12)
}

/// A spawned pawn always names its controller; NONE never reaches the world.
#[test]
fn a_spawned_pawn_always_names_its_controller() {
    let mut os = fresh();
    let player = os.add_player(None, Some("Ann"), None, None);
    os.add_agent(7, None, None, true, Some("owner"));
    assert_eq!(os.get_character(player).unwrap().controller, ControllerKind::Human);
    assert_eq!(os.get_character(7).unwrap().controller, ControllerKind::Agent);
    for ch in os.characters.values() {
        assert_ne!(
            ch.controller,
            ControllerKind::None,
            "pawn {} was spawned unclaimed",
            ch.id
        );
    }
}

/// Every player command refuses a pawn a human does not drive (the accessor, not ten ifs).
#[test]
fn every_player_command_refuses_a_pawn_a_human_does_not_drive() {
    let mut os = fresh();
    os.add_agent(7, None, None, true, Some("owner"));
    assert!(!os.walk_player(7, 4, 4), "walkPlayer moved an agent");
    assert!(!os.warp_player(7, 4, 4), "warpPlayer teleported an agent");
    assert!(!os.sit_player_at(7, 4, 4));
    assert!(!os.set_player_dir(7, Some(Direction::Left)));
    assert!(!os.set_player_sit(7, true));
    assert_eq!(os.set_player_afk(7, Some(true)), None);
    assert!(!os.walk_player_to_action(7, 4, 4));
    assert!(os.player_spot(7).is_none(), "an agent has no player spot");

    let p = os.add_player(None, Some("Ann"), None, None);
    assert!(os.set_player_dir(p, Some(Direction::Left)));
    assert_eq!(os.get_character(p).unwrap().held_dir, Some(Direction::Left));
    assert!(os.player_spot(p).is_some());
}

/// An unclaimed pawn stands still instead of being driven by the agent FSM, and says so once.
#[test]
fn an_unclaimed_pawn_stands_still_instead_of_being_driven_by_the_agent_fsm() {
    let mut os = fresh();
    os.add_agent(7, None, None, true, Some("owner"));
    os.characters.get_mut(&7).unwrap().controller = ControllerKind::None;
    let before = {
        let c = os.get_character(7).unwrap();
        (c.tile_col, c.tile_row, c.state)
    };
    assert!(!os.unclaimed_warned());
    for _ in 0..40 {
        os.update(1.0 / 20.0, NOW);
    }
    let c = os.get_character(7).unwrap();
    assert_eq!((c.tile_col, c.tile_row, c.state), before, "an unclaimed pawn moved");
    assert!(os.unclaimed_warned(), "the warning was never given");
}

/// The zero value is the one that grants nothing.
#[test]
fn the_controller_lives_on_the_pawn_base_so_every_pawn_kind_has_one() {
    assert_eq!(ControllerKind::None as u8, 0);
    assert_eq!(ControllerKind::default(), ControllerKind::None);
    assert_eq!(Character::default().controller, ControllerKind::None);
}

/// Every ControllerKind has code that drives it: a case in the dispatch, or the place its own
/// pawn kind is synced (PET: the pet world and the crate's sync contract).
#[test]
fn every_controller_kind_has_code_that_drives_it() {
    let src = |p: &str| std::fs::read_to_string(format!("{}/src/{p}", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let engine = src("engine/office_state/mod.rs");
    assert!(engine.contains("── Controller dispatch"), "the dispatch block is gone");
    let all = [
        engine,
        src("engine/office_state/karts.rs"),
        src("engine/office_state/players.rs"),
        src("lib.rs"),
    ]
    .concat();
    for name in ["Human", "Agent", "Pet", "Racer"] {
        let token = format!("ControllerKind::{name}");
        assert!(all.contains(&token), "{token} exists but nothing drives it");
    }
}
