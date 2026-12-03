//! seatUnblock.int.test.ts: unblocking one's own seat restores exactly what was there.

mod support;

use pa_sim::types::*;
use support::{place, world};

fn seated(can_walk_over: bool) -> (pa_sim::OfficeState, (i32, i32)) {
    let mut chair = place("WOODEN_CHAIR_BACK", 6, 6, None);
    chair.uid = "chair".into();
    if can_walk_over {
        chair.can_walk_over = Some(true);
    }
    let mut os = world(vec![chair], 16, 16);
    let (uid, key) = os
        .points
        .iter()
        .find(|(_, p)| p.posture == Posture::Sit)
        .map(|(u, p)| (u.clone(), (p.col, p.row)))
        .expect("the chair yielded no seat");
    os.add_agent(1, Some("char_0"), None, false, None);
    os.characters.get_mut(&1).unwrap().home_point_id = Some(uid);
    (os, key)
}

fn blocked(os: &pa_sim::OfficeState) -> Vec<(i32, i32)> {
    os.blocked_tiles.iter().collect()
}

/// A seat that was never blocked does not become blocked.
#[test]
fn a_seat_that_was_never_blocked_does_not_become_blocked() {
    let (mut os, key) = seated(true);
    assert!(
        !os.blocked_tiles.contains(key.0, key.1),
        "the fixture no longer produces a walkable seat"
    );
    let before = blocked(&os);
    os.with_own_seat_unblocked(1, |_| ());
    assert!(
        !os.blocked_tiles.contains(key.0, key.1),
        "the seat was blocked by the code meant to unblock it"
    );
    assert_eq!(blocked(&os), before);
}

/// A seat that was blocked is blocked again afterwards, and was open during the callback.
#[test]
fn a_seat_that_was_blocked_is_blocked_again_afterwards() {
    let (mut os, key) = seated(false);
    assert!(
        os.blocked_tiles.contains(key.0, key.1),
        "the fixture no longer produces a blocked seat"
    );
    let before = blocked(&os);
    let seen = os.with_own_seat_unblocked(1, |os| os.blocked_tiles.contains(key.0, key.1));
    assert!(!seen, "the callback must run with the seat unblocked");
    assert_eq!(blocked(&os), before);
}
