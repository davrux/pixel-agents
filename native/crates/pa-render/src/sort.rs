//! The display-list order (RENDER-25).
//!
//! Drawing order is ascending depth. Equal depths are broken deterministically by (kind, id)
//! (DEV-23, owner decision of 2026-11-27) instead of by Phaser's history-dependent stable sort. For
//! the statics this is the same order the TypeScript client has — a static's id is its creation
//! index and the kinds are ordered as the TS list was built — so only the tie between two MOVING
//! objects differs, which is the case the TS leaves to chance.
//!
//! [`phaser_stable_sort`] is Phaser's own behaviour, kept as a reference: `DisplayList.depthSort`
//! sorts the list IN PLACE with `sortByDepth` (`a._depth - b._depth`) through a stable sort, so
//! the result of one frame is the input of the next. The renderer does not use it; the oracle
//! replays it against Node to prove the tie semantics DEV-23 replaced.

use std::cmp::Ordering;

use crate::types::Sprite;

/// A total order on depths: ordinary numbers by value (`-0 == 0`, unlike `f64::total_cmp`, because
/// `a - b` is `0` for them in `sortByDepth`), NaN after everything and equal to itself.
pub fn depth_cmp(a: f64, b: f64) -> Ordering {
    match (a.is_nan(), b.is_nan()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => a.partial_cmp(&b).unwrap_or(Ordering::Equal),
    }
}

/// The draw order of two sprites: depth, then kind, then id.
pub fn sprite_cmp(a: &Sprite, b: &Sprite) -> Ordering {
    depth_cmp(a.depth, b.depth)
        .then(a.kind.cmp(&b.kind))
        .then(a.id.cmp(&b.id))
}

/// Sorts by depth, then kind, then id (DEV-23). Stable, so sprites equal in all three keep the
/// order they were given in.
pub fn sort_display(sprites: &mut [Sprite]) {
    sprites.sort_by(sprite_cmp);
}

/// Phaser's `DisplayList.depthSort`: an in-place STABLE sort by `depth(item)`, so items of equal
/// depth keep the order the previous sort left them in. `Device.features.stableSort` is true in
/// every browser the client runs in, so Phaser uses `Array.prototype.sort` there, which is stable;
/// this is the same function.
pub fn phaser_stable_sort<T>(items: &mut [T], depth: impl Fn(&T) -> f64) {
    items.sort_by(|a, b| depth_cmp(depth(a), depth(b)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{PageId, SpriteFlags, SpriteKind, TexRef};

    fn s(depth: f64, kind: SpriteKind, id: u64) -> Sprite {
        Sprite {
            tex: TexRef::Page(PageId(0)),
            src: [0.0; 4],
            quad: [[0.0; 2]; 4],
            depth,
            kind,
            id,
            tint: [1.0; 3],
            alpha: 1.0,
            flags: SpriteFlags::default(),
        }
    }

    #[test]
    fn render_25_ties_by_kind_then_id() {
        let mut v = vec![
            s(1.0, SpriteKind::Pet, 9),
            s(1.0, SpriteKind::Character, 2),
            s(0.5, SpriteKind::Label, 0),
            s(1.0, SpriteKind::Character, 1),
        ];
        sort_display(&mut v);
        let order: Vec<_> = v.iter().map(|x| (x.kind, x.id)).collect();
        assert_eq!(
            order,
            vec![
                (SpriteKind::Label, 0),
                (SpriteKind::Character, 1),
                (SpriteKind::Character, 2),
                (SpriteKind::Pet, 9)
            ]
        );
    }

    #[test]
    fn negative_zero_and_zero_tie() {
        let mut v = vec![s(0.0, SpriteKind::Pet, 1), s(-0.0, SpriteKind::Pet, 0)];
        sort_display(&mut v);
        assert_eq!(v[0].id, 0);
        assert_eq!(depth_cmp(-0.0, 0.0), Ordering::Equal);
    }

    #[test]
    fn nan_sorts_last_and_the_order_is_total() {
        let mut v = vec![
            s(f64::NAN, SpriteKind::Pet, 0),
            s(5.0, SpriteKind::Pet, 1),
            s(f64::NAN, SpriteKind::Pet, 2),
        ];
        sort_display(&mut v);
        assert_eq!(v.iter().map(|x| x.id).collect::<Vec<_>>(), vec![1, 0, 2]);
    }

    #[test]
    fn phaser_ties_keep_the_previous_order() {
        // (depth, name): B and A tie at depth 1; the list order decides.
        let mut list = vec![(1.0, 'B'), (1.0, 'A'), (0.0, 'C')];
        phaser_stable_sort(&mut list, |x| x.0);
        assert_eq!(list.iter().map(|x| x.1).collect::<String>(), "CBA");
    }
}
