//! warpStyle.int.test.ts (engine half): the owner chooses how a pawn arrives and leaves; the
//! duration belongs to the world because the body moves at the boundary.

mod support;

use pa_sim::effects::*;
use pa_sim::types::*;
use support::{NOW, world};

fn tick(os: &mut pa_sim::OfficeState, seconds: f64) {
    for _ in 0..(seconds / (1.0 / 20.0)).round() as usize {
        os.update(1.0 / 20.0, NOW);
    }
}

/// The table is well formed, and every style the client must fetch has its art.
#[test]
fn the_table_is_well_formed_and_every_style_the_client_must_fetch_has_its_art() {
    let ids: Vec<WarpStyleId> = WARP_STYLES.iter().map(|w| w.id).collect();
    let unique: std::collections::HashSet<_> = ids.iter().collect();
    assert_eq!(unique.len(), ids.len());
    assert!(ids.contains(&DEFAULT_WARP_STYLE));
    for w in &WARP_STYLES {
        assert!(w.duration_sec > 0.0 && !w.label.is_empty(), "{}", w.key);
        let Some(sheet) = w.sheet else { continue };
        assert!(
            EFFECT_SHEETS.iter().any(|s| s.id == sheet.id),
            "{} names an unknown sheet",
            w.key
        );
        let file = format!(
            "{}/../../../assets/effects/{}.png",
            env!("CARGO_MANIFEST_DIR"),
            sheet.id
        );
        assert!(std::path::Path::new(&file).exists(), "{}: no art at {file}", w.key);
    }
}

/// An unknown or empty style resolves to the default, never to no effect.
#[test]
fn an_unknown_or_empty_style_resolves_to_the_default_never_to_no_effect() {
    assert_eq!(warp_style(None).id, DEFAULT_WARP_STYLE);
    assert_eq!(warp_style_str("").id, DEFAULT_WARP_STYLE);
    assert_eq!(warp_style_str("kaboom").id, DEFAULT_WARP_STYLE);
    assert_eq!(warp_style_str("implode").id, WarpStyleId::Implode);
    assert_eq!(WarpStyleId::parse("implode"), Some(WarpStyleId::Implode));
    for junk in ["", "IMPLODE", "matrix ", "42"] {
        assert_eq!(WarpStyleId::parse(junk), None, "accepted {junk:?}");
    }
}

/// A warp plays the OWNER's style, and the body moves when THAT style says so.
#[test]
fn a_warp_plays_the_owners_style_and_the_body_moves_when_that_style_says_so() {
    let mut os = world(vec![], 16, 16);
    os.set_warp_style_pref("owner", WarpStyleId::Implode);
    let id = os.add_player(
        Some("char_0"),
        Some("Owner McDisplayname"),
        Some(Tile::new(2, 2)),
        Some("owner"),
    );
    tick(&mut os, 2.0);
    let ch = |os: &pa_sim::OfficeState| os.get_character(id).unwrap().clone();
    assert_eq!(ch(&os).matrix_effect, None);
    assert_eq!(ch(&os).warp_style, None, "the style outlived its phase");
    assert!(os.warp_player(id, 9, 9));
    assert_eq!(ch(&os).matrix_effect, Some(WarpPhase::Despawn));
    assert_eq!(ch(&os).warp_style, Some(WarpStyleId::Implode));
    let phase = warp_style(Some(WarpStyleId::Implode)).duration_sec;
    tick(&mut os, phase * 0.3);
    assert_eq!(
        (ch(&os).tile_col, ch(&os).tile_row),
        (2, 2),
        "moved before the effect could hide it"
    );
    tick(&mut os, phase * 0.8);
    assert_eq!((ch(&os).tile_col, ch(&os).tile_row), (9, 9), "never arrived");
    assert_eq!(ch(&os).matrix_effect, Some(WarpPhase::Spawn));
    assert_eq!(ch(&os).warp_style, Some(WarpStyleId::Implode));
    tick(&mut os, phase + 0.2);
    assert_eq!(ch(&os).matrix_effect, None);
    assert_eq!(ch(&os).warp_style, None);
}

/// A longer style keeps the body in place longer — the durations are actually read.
#[test]
fn a_longer_style_keeps_the_body_in_place_longer_the_durations_are_actually_read() {
    let mut os = world(vec![], 16, 16);
    os.set_warp_style_pref("slowpoke", WarpStyleId::Phoenix);
    let id = os.add_player(
        Some("char_0"),
        Some("Slow Poke"),
        Some(Tile::new(2, 2)),
        Some("slowpoke"),
    );
    tick(&mut os, 3.0);
    os.warp_player(id, 9, 9);
    tick(&mut os, warp_style(Some(WarpStyleId::Implode)).duration_sec + 0.05);
    let at = |os: &pa_sim::OfficeState| {
        (
            os.get_character(id).unwrap().tile_col,
            os.get_character(id).unwrap().tile_row,
        )
    };
    assert_eq!(at(&os), (2, 2), "phoenix moved the body on implode's schedule");
    tick(&mut os, warp_style(Some(WarpStyleId::Phoenix)).duration_sec);
    assert_eq!(at(&os), (9, 9));
}

/// A pawn with no owner preference warps in the default style.
#[test]
fn a_pawn_with_no_owner_preference_warps_in_the_default_style() {
    let mut os = world(vec![], 16, 16);
    let id = os.add_player(
        Some("char_0"),
        Some("Nobody"),
        Some(Tile::new(2, 2)),
        Some("nobody-set-this"),
    );
    assert_eq!(os.get_character(id).unwrap().warp_style, Some(DEFAULT_WARP_STYLE));
}

/// The style follows the ACCOUNT, not the name shown on the avatar.
#[test]
fn the_style_follows_the_account_not_the_name_shown_on_the_avatar() {
    let mut os = world(vec![], 16, 16);
    os.set_warp_style_pref("u-42", WarpStyleId::Beam);
    let mine = os.add_player(
        Some("char_0"),
        Some("Ada Lovelace"),
        Some(Tile::new(2, 2)),
        Some("u-42"),
    );
    assert_eq!(os.get_character(mine).unwrap().warp_style, Some(WarpStyleId::Beam));
    let other = os.add_player(
        Some("char_0"),
        Some("u-42"),
        Some(Tile::new(5, 5)),
        Some("someone-else"),
    );
    assert_eq!(
        os.get_character(other).unwrap().warp_style,
        Some(DEFAULT_WARP_STYLE),
        "a display name was a key"
    );
}
