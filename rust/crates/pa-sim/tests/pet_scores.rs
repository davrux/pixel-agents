//! The engine half of `server/src/petScores.int.test.ts`: a finished fight is reported ONCE, on
//! the winner's SCUFFLE → WIN, by pet SLOT (`dog_0`), and drained by the read. (The tally store is
//! the server's SQLite and not part of the engine.)

mod pet_support;

use pa_sim::constants::PET_SCUFFLE_DURATION_SEC;
use pa_sim::types::*;
use pet_support::*;

#[test]
fn a_finished_fight_is_reported_once_by_slot_with_the_winner_named_first() {
    let mut os = world(16, 12);
    place_variant(&mut os, 1, PetKind::Dog, 0, 4, 4);
    place_variant(&mut os, 2, PetKind::Cat, 1, 5, 4);
    decide(&mut os, |p| {
        if p.kind == PetKind::Dog {
            PetAction::Chase
        } else {
            PetAction::Wander
        }
    });
    tick(&mut os, 1.0);
    assert_eq!(pet(&os, 1).state, PetState::Scuffle, "no cloud to finish");
    assert!(os.take_scuffle_results().is_empty(), "reported before the fight ended");
    tick(&mut os, PET_SCUFFLE_DURATION_SEC + 0.3);
    let results = os.take_scuffle_results();
    assert_eq!(results.len(), 1, "expected exactly one result");
    let mut pair = [results[0].winner.as_str(), results[0].loser.as_str()];
    pair.sort();
    assert_eq!(pair, ["cat_1", "dog_0"], "not reported by slot");
    let dog_won = pet(&os, 1).scuffle_won;
    assert_eq!(results[0].winner, if dog_won { "dog_0" } else { "cat_1" });
    assert_eq!(results[0].loser, if dog_won { "cat_1" } else { "dog_0" });
    assert!(os.take_scuffle_results().is_empty());
}
