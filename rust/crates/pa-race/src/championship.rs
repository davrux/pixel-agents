//! `race/championship.ts`: what a finish is worth over a season, and how a table sorts.

use std::cmp::Ordering;

/// `POINTS`: F1's table — the gap at the front is worth more than the gap at the back.
pub const POINTS: [i32; 10] = [25, 18, 15, 12, 10, 8, 6, 4, 2, 1];

/// `pointsFor`: places past the table and place 0 (unfinished) score nothing.
pub fn points_for(place: i32) -> i32 {
    if place < 1 {
        return 0;
    }
    POINTS.get((place - 1) as usize).copied().unwrap_or(0)
}

/// `StandingRow`: one driver's season, as a board shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StandingRow {
    pub user_id: String,
    pub name: String,
    pub points: i32,
    pub starts: i32,
    pub wins: i32,
    pub best_place: i32,
}

/// `bySeason`: points, then wins, then best finish (0 = none, sorted as 99).
pub fn by_season(a: &StandingRow, b: &StandingRow) -> Ordering {
    if b.points != a.points {
        return b.points.cmp(&a.points);
    }
    if b.wins != a.wins {
        return b.wins.cmp(&a.wins);
    }
    let best = |p: i32| if p == 0 { 99 } else { p };
    best(a.best_place).cmp(&best(b.best_place))
}
