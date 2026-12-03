//! The hand-written tree makes the mistreevous tree's decision for all 256 blackboards.

mod common;

use pa_sim::pet_brain::{PetBlackboard, PetBrain};

#[test]
fn every_blackboard_decides_as_the_original() {
    let f = common::fixture("brain.json");
    let mut brain = PetBrain::new();
    for row in f["rows"].as_array().unwrap() {
        let m = row[0].as_u64().unwrap();
        let bit = |i: u32| m & (1 << i) != 0;
        let bb = PetBlackboard {
            wants_to_rest: bit(0),
            wants_coffee: bit(1),
            wants_talk: bit(2),
            can_rest: bit(3),
            can_chase: bit(4),
            threatened: bit(5),
            can_drink: bit(6),
            can_talk: bit(7),
        };
        assert_eq!(
            brain.decide(bb).as_str(),
            row[1].as_str().unwrap(),
            "blackboard {m:08b}"
        );
    }
}
