//! `shared/src/office/engine/entity.ts`: the transform + tile-movement substrate every moving pawn
//! shares (characters and pets), so movement is not reimplemented per kind.

use crate::constants::TILE_SIZE;
use crate::types::{Character, Direction, Path, Pet};

/// `MovingEntity`: what shared movement code needs of a pawn.
pub trait MovingEntity {
    fn dir_mut(&mut self) -> &mut Direction;
    fn pos_mut(&mut self) -> (&mut f64, &mut f64);
    fn tile(&self) -> (i32, i32);
    fn set_tile(&mut self, col: i32, row: i32);
    fn path_mut(&mut self) -> &mut Path;
    fn move_progress_mut(&mut self) -> &mut f64;
}

macro_rules! moving {
    ($t:ty) => {
        impl MovingEntity for $t {
            fn dir_mut(&mut self) -> &mut Direction {
                &mut self.dir
            }
            fn pos_mut(&mut self) -> (&mut f64, &mut f64) {
                (&mut self.x, &mut self.y)
            }
            fn tile(&self) -> (i32, i32) {
                (self.tile_col, self.tile_row)
            }
            fn set_tile(&mut self, col: i32, row: i32) {
                self.tile_col = col;
                self.tile_row = row;
            }
            fn path_mut(&mut self) -> &mut Path {
                &mut self.path
            }
            fn move_progress_mut(&mut self) -> &mut f64 {
                &mut self.move_progress
            }
        }
    };
}
moving!(Character);
moving!(Pet);

/// `tileCenter`.
#[inline]
pub fn tile_center(col: i32, row: i32) -> (f64, f64) {
    (
        (col * TILE_SIZE + TILE_SIZE / 2) as f64,
        (row * TILE_SIZE + TILE_SIZE / 2) as f64,
    )
}

/// `directionBetween`.
fn direction_between(fc: i32, fr: i32, tc: i32, tr: i32) -> Direction {
    let (dc, dr) = (tc - fc, tr - fr);
    if dc > 0 {
        Direction::Right
    } else if dc < 0 {
        Direction::Left
    } else if dr > 0 {
        Direction::Down
    } else {
        Direction::Up
    }
}

/// `snapToTile`.
pub fn snap_to_tile<E: MovingEntity + ?Sized>(e: &mut E) {
    let (c, r) = e.tile();
    let (cx, cy) = tile_center(c, r);
    let (x, y) = e.pos_mut();
    *x = cx;
    *y = cy;
}

/// `stepAlongPath`: face the next step, lerp, and on arrival commit the tile and shift the path.
pub fn step_along_path<E: MovingEntity + ?Sized>(e: &mut E, dt: f64, speed_px_per_sec: f64) {
    let Some(next) = e.path_mut().front().copied() else {
        return;
    };
    let (c, r) = e.tile();
    *e.dir_mut() = direction_between(c, r, next.col, next.row);
    let mp = e.move_progress_mut();
    *mp += (speed_px_per_sec / TILE_SIZE as f64) * dt;
    let progress = *mp;
    let from = tile_center(c, r);
    let to = tile_center(next.col, next.row);
    let t = progress.min(1.0);
    {
        let (x, y) = e.pos_mut();
        *x = from.0 + (to.0 - from.0) * t;
        *y = from.1 + (to.1 - from.1) * t;
    }
    if progress >= 1.0 {
        e.set_tile(next.col, next.row);
        let (x, y) = e.pos_mut();
        *x = to.0;
        *y = to.1;
        e.path_mut().pop_front();
        *e.move_progress_mut() = 0.0;
    }
}
