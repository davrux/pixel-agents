//! Kart racing, headless — the Rust port of `shared/src/office/race`.
//!
//! Everything here is a pure function of its arguments (plus an injected random source where the
//! TypeScript called `Math.random`), so a whole race runs in a test loop. The engine (`pa-sim`)
//! owns the karts and the race and calls into this crate each tick; what a lap or a finish MEANS
//! to a room (chat lines, scores) stays the caller's business.
//!
//! One module per TypeScript file; every item's doc comment names its source.

pub mod championship;
pub mod constants;
pub mod grid;
pub mod helmets;
pub mod items;
pub mod jsmath;
pub mod kart;
pub mod kart_art;
pub mod kart_spec;
pub mod race_state;
pub mod racer_driver;
pub mod racer_names;
pub mod track;

pub use constants::TILE_SIZE;

/// `Math.round` as JavaScript defines it: halves go towards +∞ (Rust's `round` goes away from 0).
#[inline]
pub fn js_round(x: f64) -> f64 {
    let r = x.round();
    if x - r == 0.5 { r + 1.0 } else { r }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::{GroundMap, TileSet, can_step, is_walkable};

    #[test]
    fn js_round_rounds_halves_up() {
        assert_eq!(js_round(2.5), 3.0);
        assert_eq!(js_round(-2.5), -2.0);
        assert_eq!(js_round(-2.6), -3.0);
        assert_eq!(js_round(0.49999999999999994), 0.0);
    }

    #[test]
    fn grid_walkability_and_walls() {
        let map = GroundMap::new(3, 2, vec![0, grid::VOID, 0, 0, 0, 0]);
        let mut blocked = TileSet::new(3, 2);
        blocked.insert(2, 1);
        assert!(!blocked.insert(-1, 0), "an out-of-map key is dropped");
        assert!(is_walkable(0, 0, &map, &blocked));
        assert!(!is_walkable(1, 0, &map, &blocked), "VOID");
        assert!(!is_walkable(2, 1, &map, &blocked), "blocked");
        assert!(!is_walkable(3, 0, &map, &blocked), "out of bounds");
        let mut walls = pa_world::layout::Walls {
            vertical: vec![false; 4 * 2],
            horizontal: vec![false; 3 * 3],
            ..Default::default()
        };
        walls.vertical[4 + 1] = true; // between (0,1) and (1,1)
        assert!(!can_step(0, 1, 1, 1, &map, &blocked, Some(&walls)));
        assert!(can_step(0, 1, 1, 1, &map, &blocked, None));
        assert_eq!(blocked.iter().collect::<Vec<_>>(), vec![(2, 1)]);
    }
}
