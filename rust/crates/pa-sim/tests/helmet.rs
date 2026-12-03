//! The engine half of server/src/helmet.int.test.ts — a helmet is worn only while driving and
//! comes from the ACCOUNT. (The table checks are pa-race's; the store checks are the server's.)

mod common;
mod race_support;

use pa_race::helmets::helmets;
use race_support::*;

/// A helmet is worn only while driving, and comes from the ACCOUNT.
#[test]
fn a_helmet_is_worn_only_while_driving_and_comes_from_the_account() {
    let mut os = world("raceway");
    let (id, _) = player_at_car(&mut os, "Helm");
    assert_eq!(os.characters[&id].helmet, "", "a pawn on foot is wearing a helmet");
    os.set_helmet_pref("helm", &helmets()[7].id);
    assert!(os.board_kart(id, None, None));
    assert_eq!(
        os.characters[&id].helmet,
        helmets()[7].id,
        "getting in did not put the helmet on"
    );
    assert!(os.board_kart(id, None, None), "boarding again is how you get out");
    assert_eq!(os.characters[&id].helmet, "", "getting out left the helmet on");
}

/// Somebody else's preference is never worn by mistake.
#[test]
fn somebody_elses_preference_is_never_worn_by_mistake() {
    let mut os = world("raceway");
    os.set_helmet_pref("helm", &helmets()[2].id);
    let (other, _) = player_at_car(&mut os, "Helm2");
    assert!(os.board_kart(other, None, None));
    assert_eq!(
        os.characters[&other].helmet, "",
        "a driver wore an account that is not theirs"
    );
}
