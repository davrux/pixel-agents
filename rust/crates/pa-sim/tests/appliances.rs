//! appliances.int.test.ts: an appliance decides what happens there, and who may use it.

mod support;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use pa_sim::engine::pets::{PetAffordances, create_pet};
use pa_sim::rng::Rng;
use pa_sim::types::*;
use pa_world::layout::{Action, PlacedFurniture};
use support::{NOW, place, world};

fn kinds(os: &pa_sim::OfficeState) -> HashMap<String, usize> {
    let mut out = HashMap::new();
    for p in os.points.values() {
        let k = match p.appliance {
            Some(a) => appliance_str(a).to_owned(),
            None => format!("none({:?})", p.posture),
        };
        *out.entry(k).or_default() += 1;
    }
    out
}

fn appliance(pose: ApplianceKind) -> Option<Action> {
    Some(Action::Appliance { pose })
}

/// A coffee machine yields coffee stand points, and a seat yields none.
#[test]
fn a_coffee_machine_yields_coffee_stand_points_and_a_seat_yields_none() {
    let os = world(
        vec![place("COFFEE_MACHINE", 4, 4, None), place("SOFA_BACK", 8, 8, None)],
        16,
        16,
    );
    let k = kinds(&os);
    assert!(k.get("coffee").copied().unwrap_or(0) > 0, "{k:?}");
    assert_eq!(k.get("pet_feed").copied().unwrap_or(0), 0);
    for p in os.points.values() {
        if p.posture == Posture::Sit {
            assert_eq!(p.appliance, None, "a seat must never carry an appliance kind");
        }
    }
}

/// An appliance declared as a bowl yields pet_feed points and no coffee.
#[test]
fn an_appliance_declared_as_a_bowl_yields_pet_feed_points_and_no_coffee() {
    let os = world(
        vec![place("SOFA_BACK", 4, 4, appliance(ApplianceKind::PetFeed))],
        16,
        16,
    );
    let k = kinds(&os);
    assert!(k.get("pet_feed").copied().unwrap_or(0) > 0, "{k:?}");
    assert_eq!(k.get("coffee").copied().unwrap_or(0), 0);
}

fn affordances_for(furniture: Vec<PlacedFurniture>) -> PetAffordances {
    let mut os = world(furniture, 16, 16);
    let mut r = Rng::seeded(3);
    os.insert_pet(create_pet(1, PetKind::Dog, 0, Tile::new(2, 2), &mut r));
    let seen: Arc<Mutex<Option<PetAffordances>>> = Arc::new(Mutex::new(None));
    let s = seen.clone();
    os.set_pet_decider(Some(Box::new(move |_p, aff, _r| {
        *s.lock().unwrap() = Some(aff);
        PetAction::Wander
    })));
    for _ in 0..200 {
        if seen.lock().unwrap().is_some() {
            break;
        }
        os.update(1.0 / 20.0, NOW);
    }
    let got = *seen.lock().unwrap();
    got.expect("the pet never asked its brain for a decision")
}

/// The decisive one: a placed coffee machine never makes a pet thirsty.
#[test]
fn a_pet_may_drink_only_when_a_bowl_exists_never_because_a_coffee_machine_does() {
    assert!(
        !affordances_for(vec![place("COFFEE_MACHINE", 6, 6, None)]).can_drink,
        "offered the coffee machine"
    );
    assert!(
        !affordances_for(vec![place("SOFA_BACK", 6, 6, None)]).can_drink,
        "a seat is not a drink target"
    );
    assert!(affordances_for(vec![place("SOFA_BACK", 6, 6, appliance(ApplianceKind::PetFeed))]).can_drink);
    assert!(!affordances_for(vec![]).can_drink, "no appliance at all, no visit");
    assert!(
        affordances_for(vec![place("SOFA_BACK", 6, 6, appliance(ApplianceKind::Drink))]).can_drink,
        "fountain"
    );
}

/// The usage matrix is the one thing that decides who may go where.
#[test]
fn the_usage_matrix_is_the_one_thing_that_decides_who_may_go_where() {
    let chars: Vec<ApplianceKind> = APPLIANCES.iter().filter(|a| a.character).map(|a| a.kind).collect();
    let pets: Vec<ApplianceKind> = APPLIANCES.iter().filter(|a| a.pet).map(|a| a.kind).collect();
    assert_eq!(chars, APPLIANCES_FOR_CHARACTER.to_vec());
    assert_eq!(pets, APPLIANCES_FOR_PET.to_vec());
    assert_eq!(chars, vec![ApplianceKind::Coffee, ApplianceKind::Drink]);
    assert_eq!(pets, vec![ApplianceKind::Drink, ApplianceKind::PetFeed]);
    assert_eq!(appliance_spec(ApplianceKind::Coffee).pose, "coffee");
    assert_eq!(appliance_spec(ApplianceKind::Drink).pose, "drink");
    assert_eq!(appliance_spec(ApplianceKind::PetFeed).pose, "feed");
}
