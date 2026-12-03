//! `race/track.ts`: what makes a map a race track — gates, a starting grid, and a lap count, all
//! read off the map's own tile actions (`raceGate`, `raceStart`, `raceFinish`) plus `laps`. A map
//! IS a track exactly when it has at least two gates and one grid slot; there is deliberately no
//! boolean saying so, because a flag can contradict the objects.
//!
//! Gates rather than "cross the finish again": a ring of checkpoints passed IN ORDER is what makes
//! cutting the infield and turning round on the line worthless, and it gives position and respawn
//! for free.

use std::collections::BTreeMap;

use pa_world::layout::{Action, Layout, SurfaceKind};

use crate::constants::TILE_SIZE;
use crate::grid::TileSet;
use crate::jsmath::{atan2, cos, hypot, sin};

/// `RaceGate`: one checkpoint.
#[derive(Clone, Debug, PartialEq)]
pub struct RaceGate {
    /// Position in the lap; gate 0 is the finish line.
    pub index: usize,
    /// Every `(col, row)` the gate covers, in the order the map listed them (row-major). A gate is
    /// a LINE across the road (a handful of cells), so a Vec is the set — membership is a scan.
    pub tiles: Vec<(i32, i32)>,
    /// Pixel centre of the covered tiles: where a respawn puts a kart, and what distances are
    /// measured to.
    pub x: f64,
    pub y: f64,
}

/// `RaceTrack`.
#[derive(Clone, Debug, PartialEq)]
pub struct RaceTrack {
    /// Gates in lap order, index 0 first. Always at least two.
    pub gates: Vec<RaceGate>,
    /// Grid slots in starting order, as pixel positions.
    pub grid: Vec<(f64, f64)>,
    /// Which way the field sets off, radians from east (clockwise on screen).
    pub start_heading: f64,
    pub laps: u32,
    /// A point-to-point race: true when the map places a `raceFinish`.
    pub sprint: bool,
    /// Off the racing surface but still ground — grass, sand, run-off.
    pub rough: TileSet,
    /// BOOST pads: road that throws you down it.
    pub boost: TileSet,
    /// ICE: road you keep your speed on and lose your say over.
    pub ice: TileSet,
    /// ITEM boxes.
    pub item_box: TileSet,
    /// Where a stage ENDS (the centre of its finish line), or None on a circuit.
    pub finish: Option<(f64, f64)>,
    /// Per cell, the first gate (in lap order) covering it — the lookup behind `gate_at`, so the
    /// per-tick question is one index rather than a scan over every gate's tiles.
    gate_cells: Vec<i16>,
    cols: i32,
    rows: i32,
}

const DEFAULT_LAPS: f64 = 3.0;

fn centre(col: i32, row: i32) -> (f64, f64) {
    (
        col as f64 * TILE_SIZE + TILE_SIZE / 2.0,
        row as f64 * TILE_SIZE + TILE_SIZE / 2.0,
    )
}

impl RaceTrack {
    /// Rebuild the gate lookup after editing `gates` by hand (tests build tracks that way).
    pub fn reindex_gates(&mut self) {
        self.gate_cells = vec![-1; (self.cols.max(0) * self.rows.max(0)) as usize];
        for g in self.gates.iter().rev() {
            for &(c, r) in &g.tiles {
                if c >= 0 && r >= 0 && c < self.cols && r < self.rows {
                    self.gate_cells[(r * self.cols + c) as usize] = g.index as i16;
                }
            }
        }
    }
}

/// `raceTrack`: the track a layout describes, or None. Gate numbers may be sparse, so they are
/// SORTED into lap order and re-indexed.
pub fn race_track(layout: &Layout) -> Option<RaceTrack> {
    let cols = layout.cols;
    let rows = layout.rows;
    if cols <= 0 {
        return None;
    }
    struct G {
        tiles: Vec<(i32, i32)>,
        sx: f64,
        sy: f64,
        n: f64,
    }
    let mut by_gate: BTreeMap<u32, G> = BTreeMap::new();
    let mut grid: Vec<(u32, f64, f64, f64)> = Vec::new();
    let mut finish = None;
    for (i, action) in layout.tile_actions().iter().enumerate() {
        let Some(action) = action else { continue };
        let col = i as i32 % cols;
        let row = i as i32 / cols;
        match action {
            Action::RaceGate { gate } => {
                let g = by_gate.entry(*gate).or_insert(G {
                    tiles: Vec::new(),
                    sx: 0.0,
                    sy: 0.0,
                    n: 0.0,
                });
                if !g.tiles.contains(&(col, row)) {
                    g.tiles.push((col, row));
                }
                let (x, y) = centre(col, row);
                g.sx += x;
                g.sy += y;
                g.n += 1.0;
            }
            Action::RaceStart { slot, dir } => {
                let (x, y) = centre(col, row);
                grid.push((*slot, *dir, x, y));
            }
            Action::RaceFinish => finish = Some(centre(col, row)),
            _ => {}
        }
    }
    let surface = |kind: SurfaceKind| {
        let mut set = TileSet::new(cols, rows);
        if let Some(cells) = layout.surfaces.as_ref().and_then(|s| s.get(&kind)) {
            for &cell in cells {
                let col = cell as i32 % cols;
                set.insert(col, cell as i32 / cols);
            }
        }
        set
    };
    let rough = surface(SurfaceKind::Rough);
    let ice = surface(SurfaceKind::Ice);
    let boost = surface(SurfaceKind::Boost);
    let item_box = surface(SurfaceKind::Item);
    if by_gate.len() < 2 || grid.is_empty() {
        return None;
    }
    let gates: Vec<RaceGate> = by_gate
        .into_values()
        .enumerate()
        .map(|(index, g)| RaceGate {
            index,
            tiles: g.tiles,
            x: g.sx / g.n,
            y: g.sy / g.n,
        })
        .collect();
    // Stable, like JavaScript's sort: two slots with one number keep the map's order.
    grid.sort_by_key(|g| g.0);
    // The beacon wins where one states a direction — a COMPASS bearing (0 = north), converted to
    // the engine's radians-from-east here, at the one place a stated bearing enters.
    let start_heading = match grid.iter().find(|g| g.1 >= 0.0) {
        Some(stated) => wrap_angle(((stated.1 - 90.0) * std::f64::consts::PI) / 180.0),
        None => wrap_angle(atan2(gates[1].y - gates[0].y, gates[1].x - gates[0].x)),
    };
    let mut track = RaceTrack {
        gates,
        grid: grid.iter().map(|g| (g.2, g.3)).collect(),
        start_heading,
        laps: (layout.laps.map_or(DEFAULT_LAPS, f64::from).floor()).max(1.0) as u32,
        sprint: finish.is_some(),
        finish,
        rough,
        ice,
        boost,
        item_box,
        gate_cells: Vec::new(),
        cols,
        rows,
    };
    track.reindex_gates();
    Some(track)
}

/// `isRough`.
#[inline]
pub fn is_rough(track: &RaceTrack, col: i32, row: i32) -> bool {
    track.rough.contains(col, row)
}

/// `isIce`.
#[inline]
pub fn is_ice(track: &RaceTrack, col: i32, row: i32) -> bool {
    track.ice.contains(col, row)
}

/// `isBoost`.
#[inline]
pub fn is_boost(track: &RaceTrack, col: i32, row: i32) -> bool {
    track.boost.contains(col, row)
}

/// `isItemBox`.
#[inline]
pub fn is_item_box(track: &RaceTrack, col: i32, row: i32) -> bool {
    track.item_box.contains(col, row)
}

/// `gateAt`: which gate covers this tile (the first in lap order), or None.
#[inline]
pub fn gate_at(track: &RaceTrack, col: i32, row: i32) -> Option<&RaceGate> {
    if col < 0 || row < 0 || col >= track.cols || row >= track.rows {
        return None;
    }
    let g = *track.gate_cells.get((row * track.cols + col) as usize)?;
    (g >= 0).then(|| &track.gates[g as usize])
}

/// `nextGate`: the gate after this one, wrapping — the only one a kart may pass next.
#[inline]
pub fn next_gate(track: &RaceTrack, index: usize) -> &RaceGate {
    &track.gates[(index + 1) % track.gates.len()]
}

/// `wrapAngle`: keep an angle in [0, 2π). Not cosmetic — the wire carries a heading as hundredths
/// of a radian in a `uint16`.
#[inline]
pub fn wrap_angle(rad: f64) -> f64 {
    let full = std::f64::consts::PI * 2.0;
    let wrapped = rad % full;
    if wrapped < 0.0 { wrapped + full } else { wrapped }
}

/// `headingFrom`: which way a kart at `gate` faces — the start beacon's line for gate 0, otherwise
/// at the next gate's centre.
#[inline]
pub fn heading_from(track: &RaceTrack, gate: &RaceGate) -> f64 {
    if gate.index == 0 {
        return track.start_heading;
    }
    let to = next_gate(track, gate.index);
    wrap_angle(atan2(to.y - gate.y, to.x - gate.x))
}

/// `gateBehind`: which gate a car at this point has last passed, i.e. which LEG it is on — the
/// nearest gate, then before-or-after it along the direction of travel there.
pub fn gate_behind(track: &RaceTrack, x: f64, y: f64) -> usize {
    let mut at = 0;
    let mut best = f64::INFINITY;
    for gate in &track.gates {
        let d = hypot(gate.x - x, gate.y - y);
        if d < best {
            best = d;
            at = gate.index;
        }
    }
    let gate = &track.gates[at];
    let dir = heading_from(track, gate);
    let passed = (x - gate.x) * cos(dir) + (y - gate.y) * sin(dir);
    if passed >= 0.0 {
        at
    } else {
        (at + track.gates.len() - 1) % track.gates.len()
    }
}

/// `nextPoint`: what a kart that has just passed `gate` is heading for — the next gate, or for the
/// last gate of a stage, the finish line.
#[inline]
pub fn next_point(track: &RaceTrack, gate: usize) -> (f64, f64) {
    if track.sprint
        && let Some(f) = track.finish
        && gate == track.gates.len() - 1
    {
        return f;
    }
    let g = next_gate(track, gate);
    (g.x, g.y)
}

/// `raceProgress`: gates passed, plus how much of the way to the next is done (clamped, so the
/// order is monotone within a leg). For standings, never for lap counting.
pub fn race_progress(track: &RaceTrack, lap: i32, gate: usize, x: f64, y: f64) -> f64 {
    let (tx, ty) = next_point(track, gate);
    let d = hypot(tx - x, ty - y);
    let span = hypot(tx - track.gates[gate].x, ty - track.gates[gate].y).max(1.0);
    lap as f64 * track.gates.len() as f64 + gate as f64 + (1.0 - d / span).clamp(0.0, 1.0)
}

/// `lapFraction`: how far round the lap, 0…1.
pub fn lap_fraction(track: &RaceTrack, gate: usize, x: f64, y: f64) -> f64 {
    let whole = race_progress(track, 0, gate, x, y);
    (whole / track.gates.len() as f64).clamp(0.0, 1.0)
}
