//! server/src/kartApproach.int.test.ts — clicking your car from across the map walks you to it
//! and you get in on arrival; the intent is re-checked then and cancelled by a change of mind.

mod common;
mod race_support;

use pa_race::constants::{KART_BOARD_REACH_TILES, TILE_SIZE};
use pa_race::jsmath::hypot;
use pa_sim::OfficeState;
use race_support::*;

/// A player parked on a walkable tile out of reach of every kart (`walker`).
fn walker(os: &mut OfficeState, name: &str) -> i32 {
    let id = os.add_player(Some("char_0"), Some(name), None, Some(&name.to_lowercase()));
    let karts: Vec<(f64, f64)> = os.karts.values().map(|k| (k.x, k.y)).collect();
    let grid = os
        .karts
        .values()
        .find(|k| k.owner_id == Some(id))
        .map(|k| (k.x, k.y))
        .unwrap_or(karts[0]);
    {
        let ch = os.characters.get_mut(&id).unwrap();
        ch.tile_col = (grid.0 / TILE_SIZE).floor() as i32;
        ch.tile_row = (grid.1 / TILE_SIZE).floor() as i32;
        (ch.x, ch.y) = grid;
    }
    let tiles = os.walkable_tiles.clone();
    let far = tiles.iter().find(|t| {
        let x = t.col as f64 * TILE_SIZE + TILE_SIZE / 2.0;
        let y = t.row as f64 * TILE_SIZE + TILE_SIZE / 2.0;
        if karts
            .iter()
            .any(|k| hypot(k.0 - x, k.1 - y) <= TILE_SIZE * (KART_BOARD_REACH_TILES + 6.0))
        {
            return false;
        }
        os.walk_player(id, t.col, t.row)
    });
    assert!(
        far.is_some(),
        "no reachable tile on this map is out of reach of every kart"
    );
    for _ in 0..5000 {
        if os.characters[&id].path.is_empty() {
            break;
        }
        tick(os);
    }
    assert!(
        os.characters[&id].path.is_empty(),
        "the walker never reached its starting spot"
    );
    id
}

fn run_until_boarded(os: &mut OfficeState, id: i32) -> Option<usize> {
    (0..2000).find(|_| {
        tick(os);
        os.kart_of(id).is_some()
    })
}

/// Out of reach walks; in reach is immediate.
#[test]
fn out_of_reach_walks_in_reach_is_immediate() {
    let mut os = world("raceway");
    let id = walker(&mut os, "Walker");
    let k = kart_of_owner(&os, id);
    assert!(os.walk_player_to_kart(id, k), "the walk was refused");
    assert!(os.kart_of(id).is_none(), "boarded from across the map without walking");
    assert!(!os.characters[&id].path.is_empty(), "no path was set");
    assert!(run_until_boarded(&mut os, id).is_some(), "the walker never arrived");
    assert_eq!(
        os.kart_of(id).map(|k| k.id),
        Some(k),
        "arrived and got into the wrong kart"
    );

    let (other, free) = player_at_car(&mut os, "Near");
    assert!(os.walk_player_to_kart(other, free));
    assert_eq!(
        os.kart_of(other).map(|k| k.id),
        Some(free),
        "standing on the kart did not board it"
    );
}

/// A car that is not yours is refused, even from on top of it.
#[test]
fn a_car_that_is_not_yours_is_refused_even_from_on_top_of_it() {
    let mut os = world("raceway");
    let theirs = os.add_player(Some("char_0"), Some("Owner"), None, Some("owner"));
    let other = kart_of_owner(&os, theirs);
    let id = os.add_player(Some("char_0"), Some("Picky"), None, Some("picky"));
    let mine = kart_of_owner(&os, id);
    assert_ne!(mine, other, "two people were given the same car");
    let (ox, oy) = (kart(&os, other).x, kart(&os, other).y);
    {
        let ch = os.characters.get_mut(&id).unwrap();
        ch.tile_col = (ox / TILE_SIZE).floor() as i32;
        ch.tile_row = (oy / TILE_SIZE).floor() as i32;
        (ch.x, ch.y) = (ox, oy);
    }
    assert!(!os.walk_player_to_kart(id, other), "somebody else's car was offered");
    os.board_kart(id, None, None);
    let got = os.kart_of(id).map(|k| k.id);
    assert!(got.is_none() || got == Some(mine), "boarded somebody else's car");
    if got.is_some() {
        assert!(os.board_kart(id, None, None), "could not get back out");
    }
    assert!(os.walk_player_to_kart(id, mine), "their own car was refused");
    assert!(run_until_boarded(&mut os, id).is_some(), "the walker never arrived");
    assert_eq!(os.kart_of(id).map(|k| k.id), Some(mine));
}

/// A car that vanishes while you walk leaves no intent behind.
#[test]
fn a_car_that_vanishes_while_you_walk_leaves_no_intent_behind() {
    let mut os = world("raceway");
    let id = walker(&mut os, "Late");
    let k = kart_of_owner(&os, id);
    assert!(os.walk_player_to_kart(id, k));
    assert_eq!(os.characters[&id].pending_board, Some(k), "the intent was not set");
    os.karts.shift_remove(&k);
    ticks(&mut os, 2000);
    assert!(os.kart_of(id).is_none(), "the walker ended up in a car anyway");
    assert_eq!(
        os.characters[&id].pending_board, None,
        "the intent was left on the body"
    );
}

/// A change of mind cancels the intent.
#[test]
fn a_change_of_mind_cancels_the_intent() {
    let mut os = world("raceway");
    let id = walker(&mut os, "Fickle");
    let k = kart_of_owner(&os, id);
    assert!(os.walk_player_to_kart(id, k));
    assert_eq!(os.characters[&id].pending_board, Some(k));
    let (c, r) = (os.characters[&id].tile_col, os.characters[&id].tile_row);
    assert!(os.walk_player(id, c, r + 1), "walking away was refused");
    assert_eq!(
        os.characters[&id].pending_board, None,
        "walking away kept the boarding intent"
    );
    ticks(&mut os, 2000);
    assert!(
        os.kart_of(id).is_none(),
        "a cancelled intent still put the player in a kart"
    );
}

/// Asking to approach a kart while driving does not throw you out.
#[test]
fn asking_to_approach_a_kart_while_driving_does_not_throw_you_out() {
    let mut os = world("raceway");
    let (id, mine) = driver(&mut os, "Driver");
    let someone = os.add_player(Some("char_0"), Some("Bystander"), None, Some("bystander"));
    let theirs = kart_of_owner(&os, someone);
    assert!(!os.walk_player_to_kart(id, theirs), "a driver was sent walking");
    assert_eq!(
        os.kart_of(id).map(|k| k.id),
        Some(mine),
        "the driver was tipped out of their kart"
    );
}

/// An unknown, occupied or borrowed kart is refused outright.
#[test]
fn an_unknown_occupied_or_borrowed_kart_is_refused_outright() {
    let mut os = world("raceway");
    let id = walker(&mut os, "Asker");
    assert!(
        !os.walk_player_to_kart(id, 999_999),
        "a kart that does not exist was walked to"
    );
    let k = kart_of_owner(&os, id);
    kart_mut(&mut os, k).driver_id = Some(12345);
    assert!(!os.walk_player_to_kart(id, k), "a kart with a driver was walked to");
    kart_mut(&mut os, k).driver_id = None;
    kart_mut(&mut os, k).owner_id = Some(12345);
    assert!(!os.walk_player_to_kart(id, k), "somebody else's car was walked to");
}
