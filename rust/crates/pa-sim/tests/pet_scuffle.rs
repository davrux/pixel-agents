//! `server/src/petScuffle.int.test.ts`: a chase ENDS in a cloud — a pair the server names, with a
//! winner rolled once, a beat, the loser walking off, and an immunity for both sides afterwards.

mod pet_support;

use std::sync::{Arc, Mutex};

use pa_sim::OfficeState;
use pa_sim::constants::*;
use pa_sim::engine::pets::{begin_pet_despawn, pet_pose};
use pa_sim::rng::Rng;
use pa_sim::types::*;
use pet_support::*;

fn w() -> OfficeState {
    world(24, 12)
}

fn dog_chases(os: &mut OfficeState) {
    decide(os, |p| {
        if p.kind == PetKind::Dog {
            PetAction::Chase
        } else {
            PetAction::Wander
        }
    });
}

/// The catch, not the pursuit: adjacent hunter and quarry end up in one symmetric cloud.
#[test]
fn a_hunter_that_reaches_its_quarry_puts_both_of_them_in_one_cloud() {
    let mut os = w();
    place(&mut os, 1, PetKind::Dog, 4, 4);
    place(&mut os, 2, PetKind::Cat, 5, 4);
    dog_chases(&mut os);
    tick(&mut os, 1.0);
    let (dog, cat) = (pet(&os, 1), pet(&os, 2));
    assert_eq!(
        dog.state,
        PetState::Scuffle,
        "the dog reached the cat and nothing happened"
    );
    assert_eq!(cat.state, PetState::Scuffle);
    assert_eq!(dog.scuffle_partner_id, Some(2));
    assert_eq!(cat.scuffle_partner_id, Some(1), "the pair is not symmetric");
    assert!(dog.path.is_empty() && cat.path.is_empty());
    assert_eq!(pet_pose(dog), "idle");
}

/// Every pairing of the ring catches; two of one kind never brawl.
#[test]
fn every_pairing_in_the_ring_ends_in_a_cloud_and_no_kind_is_only_a_hunter() {
    for (h, q) in [
        (PetKind::Dog, PetKind::Cat),
        (PetKind::Cat, PetKind::Bird),
        (PetKind::Bird, PetKind::Dog),
    ] {
        let mut os = w();
        place(&mut os, 1, h, 4, 4);
        place(&mut os, 2, q, 5, 4);
        decide(&mut os, |_| PetAction::Chase);
        tick(&mut os, 1.0);
        let (a, b) = (pet(&os, 1), pet(&os, 2));
        assert_eq!(a.state, PetState::Scuffle, "a {h:?} did not catch the {q:?} beside it");
        assert_eq!(b.state, PetState::Scuffle);
        assert_eq!((a.scuffle_partner_id, b.scuffle_partner_id), (Some(2), Some(1)));
        assert_ne!(a.scuffle_won, b.scuffle_won, "both believe they won");
    }
    let mut os = w();
    place(&mut os, 1, PetKind::Dog, 4, 4);
    place(&mut os, 2, PetKind::Dog, 5, 4);
    decide(&mut os, |_| PetAction::Chase);
    tick(&mut os, 2.0);
    assert_ne!(pet(&os, 1).state, PetState::Scuffle, "two dogs brawled");
    assert_eq!(pet(&os, 2).scuffle_partner_id, None);
}

/// Pursuit earns a cloud; wandering past does not.
#[test]
fn a_hunter_merely_walking_past_its_quarry_starts_nothing() {
    let mut os = w();
    place(&mut os, 1, PetKind::Dog, 4, 4);
    place(&mut os, 2, PetKind::Cat, 5, 4);
    decide(&mut os, |_| PetAction::Wander);
    tick(&mut os, 3.0);
    assert_ne!(pet(&os, 1).state, PetState::Scuffle, "a wandering dog started a brawl");
    assert_ne!(pet(&os, 2).state, PetState::Scuffle);
    assert_eq!(pet(&os, 1).scuffle_partner_id, None);
}

/// The cloud clears by itself and both sides come out cooling down.
#[test]
fn the_cloud_ends_by_itself_and_the_hunter_may_not_immediately_start_again() {
    let mut os = w();
    place(&mut os, 1, PetKind::Dog, 4, 4);
    place(&mut os, 2, PetKind::Cat, 5, 4);
    dog_chases(&mut os);
    tick(&mut os, 1.0);
    assert_eq!(pet(&os, 1).state, PetState::Scuffle);
    tick(&mut os, PET_SCUFFLE_DURATION_SEC + 0.5);
    let (dog, cat) = (pet(&os, 1), pet(&os, 2));
    assert_ne!(dog.state, PetState::Scuffle, "the cloud never cleared");
    assert_ne!(cat.state, PetState::Scuffle);
    // The ids stay through the WIN/LOSE beat; the cloud itself is over.
    tick(&mut os, PET_AFTERMATH_DURATION_SEC + 0.2);
    let (dog, cat) = (pet(&os, 1), pet(&os, 2));
    assert_eq!(dog.scuffle_partner_id, None, "a partner id outlived the pair");
    assert_eq!(cat.scuffle_partner_id, None);
    assert!(dog.chase_cooldown > 0.0, "the dog may chase again immediately");
    assert!(cat.chase_cooldown > 0.0);
    assert!(dog.chase_cooldown <= PET_SCUFFLE_COOLDOWN_SEC);
}

fn offered_for(os: &mut OfficeState, id: i32) -> Arc<Mutex<Option<bool>>> {
    let offered: Arc<Mutex<Option<bool>>> = Arc::default();
    let sink = offered.clone();
    os.set_pet_decider(Some(Box::new(move |p, aff, _: &mut Rng| {
        if p.id == id {
            sink.lock().unwrap().get_or_insert(aff.can_chase);
        }
        PetAction::Wander
    })));
    offered
}

/// The affordance is gated by the cooldown, so the brain is never offered a chase it may not take.
#[test]
fn a_pet_on_cooldown_is_not_offered_a_chase_at_all() {
    let mut os = w();
    place(&mut os, 1, PetKind::Dog, 4, 4);
    place(&mut os, 2, PetKind::Cat, 6, 4);
    let offered = offered_for(&mut os, 1);
    let held = |os: &mut OfficeState| {
        for _ in 0..20 {
            os.update(1.0 / 20.0, 0.0);
            for (id, col) in [(1, 4), (2, 6)] {
                let p = pet_mut(os, id);
                p.tile_col = col;
                p.tile_row = 4;
                p.state = PetState::Idle;
                p.wander_timer = 0.0;
                p.path.clear();
            }
        }
    };
    pet_mut(&mut os, 1).chase_cooldown = 5.0;
    held(&mut os);
    assert_eq!(
        *offered.lock().unwrap(),
        Some(false),
        "a dog still cooling down was offered the chase"
    );
    pet_mut(&mut os, 1).chase_cooldown = 0.0;
    *offered.lock().unwrap() = None;
    held(&mut os);
    assert_eq!(
        *offered.lock().unwrap(),
        Some(true),
        "with the cooldown spent it is offered again"
    );
}

/// A partner that leaves ends the cloud for the one left behind.
#[test]
fn a_cloud_never_has_one_animal_in_it() {
    let mut os = w();
    place(&mut os, 1, PetKind::Dog, 4, 4);
    place(&mut os, 2, PetKind::Cat, 5, 4);
    dog_chases(&mut os);
    tick(&mut os, 1.0);
    assert_eq!(pet(&os, 1).state, PetState::Scuffle);
    begin_pet_despawn(pet_mut(&mut os, 2), |_| {});
    tick(&mut os, 0.2);
    assert_ne!(
        pet(&os, 1).state,
        PetState::Scuffle,
        "still in a cloud with a pet that left"
    );
    assert_eq!(pet(&os, 1).scuffle_partner_id, None);
}

/// A scuffle is a PAIR: a third animal cannot join.
#[test]
fn a_third_animal_does_not_join_a_pair() {
    let mut os = w();
    place(&mut os, 1, PetKind::Dog, 4, 4);
    place(&mut os, 2, PetKind::Cat, 5, 4);
    place(&mut os, 3, PetKind::Dog, 5, 5);
    dog_chases(&mut os);
    tick(&mut os, 1.0);
    let in_cloud: Vec<&Pet> = [1, 2, 3]
        .iter()
        .map(|id| pet(&os, *id))
        .filter(|p| p.state == PetState::Scuffle)
        .collect();
    assert_eq!(in_cloud.len(), 2);
    assert!(in_cloud.iter().any(|p| p.id == 2), "the cat must be one of the two");
    assert_eq!(in_cloud[0].scuffle_partner_id, Some(in_cloud[1].id));
    assert_eq!(in_cloud[1].scuffle_partner_id, Some(in_cloud[0].id));
    let left_out = if pet(&os, 3).state == PetState::Scuffle { 1 } else { 3 };
    assert_eq!(pet(&os, left_out).scuffle_partner_id, None);
}

/// One roll for the pair; the winner barks, the loser cowers and then walks away.
#[test]
fn the_cloud_has_a_winner_once_for_the_pair_and_the_loser_walks_away() {
    let mut os = w();
    place(&mut os, 1, PetKind::Dog, 4, 4);
    place(&mut os, 2, PetKind::Cat, 5, 4);
    dog_chases(&mut os);
    tick(&mut os, 1.0);
    assert_eq!(pet(&os, 1).state, PetState::Scuffle);
    assert_ne!(pet(&os, 1).scuffle_won, pet(&os, 2).scuffle_won);
    tick(&mut os, PET_SCUFFLE_DURATION_SEC + 0.2);
    let (winner, loser) = if pet(&os, 1).scuffle_won { (1, 2) } else { (2, 1) };
    assert_eq!(pet(&os, winner).state, PetState::Win);
    assert_eq!(pet(&os, loser).state, PetState::Lose);
    assert_eq!(pet_pose(pet(&os, winner)), "talk");
    assert_eq!(pet_pose(pet(&os, loser)), "sit");
    assert_eq!(pet(&os, loser).scuffle_partner_id, Some(winner));
    let scene = tile_of(pet(&os, winner));
    let before = chebyshev(tile_of(pet(&os, loser)), scene);
    tick(&mut os, PET_AFTERMATH_DURATION_SEC + 0.2);
    assert_ne!(pet(&os, winner).state, PetState::Win, "the beat never ended");
    let l = pet(&os, loser);
    assert_eq!(l.state, PetState::Wander, "the loser did not walk away");
    assert!(!l.path.is_empty());
    assert_eq!(l.scuffle_partner_id, None);
    assert!(l.chase_cooldown > 0.0 && pet(&os, winner).chase_cooldown > 0.0);
    tick(&mut os, 2.0);
    let after = chebyshev(tile_of(pet(&os, loser)), scene);
    assert!(
        after > before,
        "the loser stayed put or came closer ({before} → {after})"
    );
}

/// Losing is about who beat you: a cat beaten by a bird backs off although cats flee no birds.
#[test]
fn a_loser_retreats_even_when_its_species_flees_nothing_of_the_sort() {
    let mut os = w();
    place(&mut os, 1, PetKind::Cat, 6, 6);
    place(&mut os, 2, PetKind::Bird, 7, 6);
    decide(&mut os, |p| {
        if p.kind == PetKind::Cat {
            PetAction::Chase
        } else {
            PetAction::Wander
        }
    });
    tick(&mut os, 1.0);
    assert_eq!(pet(&os, 1).state, PetState::Scuffle, "the cat never caught the bird");
    pet_mut(&mut os, 1).scuffle_won = false;
    pet_mut(&mut os, 2).scuffle_won = true;
    let scene = tile_of(pet(&os, 2));
    let before = chebyshev(tile_of(pet(&os, 1)), scene);
    tick(&mut os, PET_SCUFFLE_DURATION_SEC + PET_AFTERMATH_DURATION_SEC + 2.2);
    let after = chebyshev(tile_of(pet(&os, 1)), scene);
    assert!(after > before, "the beaten cat did not back off ({before} → {after})");
}

/// `PET_HUNTER_WIN_CHANCE` favours the hunter without making the quarry hopeless.
#[test]
fn the_hunter_usually_wins_and_sometimes_does_not() {
    const ROUNDS: u64 = 400;
    let mut wins = 0;
    for i in 0..ROUNDS {
        let mut os = world_from(open_layout(24, 12), 1000 + i);
        place(&mut os, 1, PetKind::Dog, 4, 4);
        place(&mut os, 2, PetKind::Cat, 5, 4);
        dog_chases(&mut os);
        tick(&mut os, 1.0);
        assert_eq!(pet(&os, 1).state, PetState::Scuffle, "round {i}: no cloud");
        assert_ne!(pet(&os, 1).scuffle_won, pet(&os, 2).scuffle_won, "round {i}: both won");
        if pet(&os, 1).scuffle_won {
            wins += 1;
        }
    }
    let rate = wins as f64 / ROUNDS as f64;
    assert!(rate > 0.5 && rate < 0.7, "the hunter won {:.1} %", rate * 100.0);
}

/// Having fought makes an animal unavailable, to everybody, for the cooldown.
#[test]
fn an_animal_that_just_fought_is_off_limits_to_everybody_for_the_cooldown() {
    let mut os = w();
    place(&mut os, 1, PetKind::Dog, 4, 4);
    place(&mut os, 2, PetKind::Cat, 5, 4);
    place(&mut os, 3, PetKind::Dog, 6, 4);
    dog_chases(&mut os);
    tick(&mut os, 1.0);
    let first = [1, 3]
        .into_iter()
        .find(|id| pet(&os, *id).state == PetState::Scuffle)
        .expect("neither dog caught the cat");
    let other = if first == 1 { 3 } else { 1 };
    assert_ne!(
        pet(&os, other).state,
        PetState::Scuffle,
        "both dogs got into the same cloud"
    );
    tick(&mut os, PET_SCUFFLE_DURATION_SEC + PET_AFTERMATH_DURATION_SEC + 3.0);
    assert!(
        pet(&os, 2).chase_cooldown > 0.0,
        "the cat came out of the fight unprotected"
    );
    assert_ne!(
        pet(&os, 2).state,
        PetState::Scuffle,
        "the other dog grabbed the cat straight away"
    );
    tick(&mut os, 20.0);
    assert_ne!(pet(&os, 2).state, PetState::Scuffle, "caught again within the immunity");
    assert!(pet(&os, 2).chase_cooldown > 0.0, "the immunity ran out far too early");

    let offered = offered_for(&mut os, other);
    for _ in 0..60 {
        os.update(1.0 / 20.0, 0.0);
        let (cc, cr) = tile_of(pet(&os, 2));
        let o = pet_mut(&mut os, other);
        o.state = PetState::Idle;
        o.wander_timer = 0.0;
        o.path.clear();
        o.tile_col = cc + 1;
        o.tile_row = cr;
    }
    assert_eq!(
        *offered.lock().unwrap(),
        Some(false),
        "offered a chase against a cat under immunity"
    );
}

/// The re-aim asks the intent's own questions, so a running chase ends when its quarry is protected.
#[test]
fn a_chase_in_flight_ends_when_its_quarry_becomes_protected() {
    let mut os = w();
    place(&mut os, 1, PetKind::Dog, 4, 4);
    place(&mut os, 2, PetKind::Cat, 9, 4);
    dog_chases(&mut os);
    os.update(1.0 / 20.0, 0.0);
    assert_eq!(pet(&os, 1).reaction, Some(Reaction::Chase), "the chase never started");
    pet_mut(&mut os, 2).chase_cooldown = PET_SCUFFLE_COOLDOWN_SEC;
    pet_mut(&mut os, 2).wander_timer = 999.0;
    tick(&mut os, PET_REACTION_REPATH_SEC + 0.1);
    assert_eq!(
        pet(&os, 1).reaction,
        None,
        "the dog kept running after a cat it cannot catch"
    );
    assert_ne!(pet(&os, 1).state, PetState::Scuffle);
    tick(&mut os, 2.0);
    assert_ne!(pet(&os, 1).state, PetState::Scuffle);
    assert_ne!(pet(&os, 2).state, PetState::Scuffle, "the immunity did not hold");
}

/// The WIN/LOSE beat is protected too: nobody grabs the loser while its badge is up.
#[test]
fn nobody_grabs_an_animal_during_the_beat() {
    let mut os = w();
    place(&mut os, 1, PetKind::Dog, 4, 4);
    place(&mut os, 2, PetKind::Cat, 5, 4);
    place(&mut os, 3, PetKind::Dog, 5, 5);
    dog_chases(&mut os);
    tick(&mut os, 1.0);
    assert_eq!(pet(&os, 2).state, PetState::Scuffle);
    let partner = pet(&os, 2).scuffle_partner_id;
    let third = if partner == Some(1) { 3 } else { 1 };
    tick(&mut os, PET_SCUFFLE_DURATION_SEC + 0.2);
    assert!(
        matches!(pet(&os, 2).state, PetState::Win | PetState::Lose),
        "the beat never started"
    );
    for _ in 0..20 {
        tick(&mut os, 0.05);
        if !matches!(pet(&os, 2).state, PetState::Win | PetState::Lose) {
            break;
        }
        assert_eq!(
            pet(&os, 2).scuffle_partner_id,
            partner,
            "the pair changed partners mid-beat"
        );
        assert!(!matches!(
            pet(&os, third).state,
            PetState::Scuffle | PetState::Win | PetState::Lose
        ));
    }
}

/// The remembered heading is never reversed, so a fleeing animal cannot ping-pong.
#[test]
fn a_fleeing_animal_does_not_double_back() {
    let mut os = w();
    place(&mut os, 1, PetKind::Cat, 8, 6);
    place(&mut os, 2, PetKind::Dog, 9, 6);
    pet_mut(&mut os, 1).flee_heading = Some((1, 0));
    decide(&mut os, |p| {
        if p.kind == PetKind::Cat {
            PetAction::Flee
        } else {
            PetAction::Sit
        }
    });
    tick(&mut os, 0.1);
    let cat = pet(&os, 1);
    assert!(!cat.path.is_empty(), "the cat did not move at all");
    let first = cat.path[0];
    assert_ne!(
        (first.col, first.row),
        (cat.tile_col - 1, cat.tile_row),
        "the cat turned round on the spot"
    );
    assert!(
        first.row != cat.tile_row || first.col > cat.tile_col,
        "expected a sideways or forward step"
    );
}

/// Pet ids start at 1 000 000 and the partner id is an i32 (the TS asserted the schema's int32).
#[test]
fn the_synced_partner_id_can_hold_a_pet_id() {
    let mut os = w();
    os.sprites.set_pet_templates(vec![Default::default()], vec![], vec![]);
    let id = os.spawn_pet_variant(PetKind::Dog, 0).expect("spawned");
    assert!((1_000_000..i32::MAX).contains(&id));
}

/// The catch radius is Chebyshev 1: diagonals count, two tiles does not.
#[test]
fn the_catch_radius_counts_diagonals_and_only_reaches_one_tile() {
    assert_eq!(PET_CATCH_RADIUS_TILES, 1);
    let caught = |dc: i32, dr: i32| {
        let mut os = w();
        place(&mut os, 1, PetKind::Dog, 6, 6);
        place(&mut os, 2, PetKind::Cat, 6 + dc, 6 + dr);
        decide(&mut os, |p| {
            if p.kind == PetKind::Dog {
                PetAction::Chase
            } else {
                PetAction::Sit
            }
        });
        for _ in 0..20 {
            os.update(1.0 / 20.0, 0.0);
            for (id, c, r) in [(1, 6, 6), (2, 6 + dc, 6 + dr)] {
                let p = pet_mut(&mut os, id);
                p.tile_col = c;
                p.tile_row = r;
            }
        }
        pet(&os, 1).state == PetState::Scuffle
    };
    assert!(caught(1, 0), "orthogonally adjacent is a catch");
    assert!(caught(1, 1), "corner to corner is a catch");
    assert!(!caught(2, 0), "two tiles apart is not");
}
