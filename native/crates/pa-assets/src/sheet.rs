//! Sheet cell addressing (`client/src/art/sheetStore.ts`): RENDER-12, RENDER-15, EDITORS-51.
//!
//! A character, pet, effect or vehicle sheet is one image. Rows are `down, up, right, left`
//! (NOT the `Direction` enum order: DOWN 0, LEFT 1, RIGHT 2, UP 3), frames run across. These
//! functions are the pure half: which rectangle of the sheet a request means, whether it is
//! mirrored, how far it is shifted down. They are compared with the TypeScript's own
//! `sheetCellFrame` / `sheetRowFrame` in `tests/fixtures/cells.json`.

use pa_shared::pose::{cell_source_row, sheet_columns, sheet_row_for_dir, synth_sit_dy};

/// Where a cell is cut from and what is done to it on the way into the atlas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellSpec {
    /// Source rect `(x, y, w, h)` in the sheet image.
    pub src: (u32, u32, u32, u32),
    /// Written flipped horizontally: a three-row sheet's `left` is its `right`, mirrored.
    pub mirror: bool,
    /// Written this many px lower inside the same box and clipped at its bottom: the seated
    /// placeholder of a character with no `sit` track. 0 unless seated.
    pub shift_y: u32,
}

/// Geometry of a registered sheet: `registerSheet(id, bitmap, frameW, frameH)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SheetGeom {
    /// Frame width, at least 1.
    pub frame_w: u32,
    /// Frame height, at least 1.
    pub frame_h: u32,
    /// `max(1, floor(w / frameW))`.
    pub cols: u32,
    /// `max(1, floor(h / frameH))`: 3 for a legacy sheet (left mirrored at pack time), 4 now.
    pub rows: u32,
}

impl SheetGeom {
    /// Geometry of a bitmap of `bitmap_w`×`bitmap_h`. A frame size of 0 is read as 1 (the TS would
    /// divide by zero; a server never sends one).
    pub fn new(bitmap_w: u32, bitmap_h: u32, frame_w: u32, frame_h: u32) -> Self {
        let (frame_w, frame_h) = (frame_w.max(1), frame_h.max(1));
        Self {
            frame_w,
            frame_h,
            cols: sheet_columns(bitmap_w, frame_w),
            rows: (bitmap_h / frame_h).max(1),
        }
    }

    /// `sheetCellFrame(id, dir, col, seated)`: `dir` is a `Direction` number (anything unknown is
    /// DOWN), `col` is clamped into the sheet.
    pub fn cell(&self, dir: i32, col: i64, seated: bool) -> CellSpec {
        let c = clamp_col(col, self.cols);
        let (src_row, mirror) = cell_source_row(dir, self.rows);
        CellSpec {
            src: (
                c * self.frame_w,
                src_row * self.frame_h,
                self.frame_w,
                self.frame_h,
            ),
            mirror,
            shift_y: if seated {
                synth_sit_dy(self.frame_h)
            } else {
                0
            },
        }
    }

    /// `sheetRowFrame(id, row, col)`: addressed by ROW (a vehicle's rows are layers). Both
    /// indexes are clamped; no mirror, no shift.
    pub fn layer(&self, row: i64, col: i64) -> CellSpec {
        let c = clamp_col(col, self.cols);
        let r = clamp_col(row, self.rows);
        CellSpec {
            src: (
                c * self.frame_w,
                r * self.frame_h,
                self.frame_w,
                self.frame_h,
            ),
            mirror: false,
            shift_y: 0,
        }
    }
}

/// `max(0, min(col, n - 1))`.
fn clamp_col(col: i64, n: u32) -> u32 {
    col.min(i64::from(n) - 1).max(0) as u32
}

/// The cache key of `sheetCellFrame`: the DIRECTION row (not the source row, so `left` of a
/// three-row sheet and `right` do not collide), the column, seated or not.
pub(crate) fn cell_key(dir: i32, col: u32, seated: bool) -> (bool, u32, u32) {
    (seated, sheet_row_for_dir(dir), col)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geometry_of_a_character_sheet() {
        let g = SheetGeom::new(112, 128, 16, 32);
        assert_eq!((g.cols, g.rows), (7, 4));
        // DOWN, LEFT, RIGHT, UP
        assert_eq!(g.cell(0, 3, false).src, (48, 0, 16, 32));
        assert_eq!(g.cell(1, 3, false).src, (48, 96, 16, 32));
        assert_eq!(g.cell(2, 3, false).src, (48, 64, 16, 32));
        assert_eq!(g.cell(3, 3, false).src, (48, 32, 16, 32));
        assert!(!g.cell(1, 3, false).mirror);
    }

    #[test]
    fn a_three_row_sheet_mirrors_right_for_left() {
        let g = SheetGeom::new(112, 96, 16, 32);
        assert_eq!(g.rows, 3);
        let left = g.cell(1, 0, false);
        assert_eq!((left.src.1, left.mirror), (64, true));
        let right = g.cell(2, 0, false);
        assert_eq!((right.src.1, right.mirror), (64, false));
        // the cache keys differ although the source row is the same
        assert_ne!(cell_key(1, 0, false), cell_key(2, 0, false));
    }

    #[test]
    fn seated_shifts_by_28_percent_with_a_floor_of_two() {
        assert_eq!(SheetGeom::new(112, 128, 16, 32).cell(0, 0, true).shift_y, 9);
        assert_eq!(SheetGeom::new(128, 64, 16, 16).cell(0, 0, true).shift_y, 4);
        assert_eq!(SheetGeom::new(16, 4, 16, 4).cell(0, 0, true).shift_y, 2);
        assert_eq!(
            SheetGeom::new(112, 128, 16, 32).cell(0, 0, false).shift_y,
            0
        );
    }

    #[test]
    fn columns_clamp_and_a_short_sheet_still_has_a_cell() {
        let g = SheetGeom::new(10, 10, 16, 32);
        assert_eq!((g.cols, g.rows), (1, 1));
        assert_eq!(g.cell(3, 99, false).src, (0, 0, 16, 32));
        let g = SheetGeom::new(112, 128, 16, 32);
        assert_eq!(g.cell(0, -5, false).src.0, 0);
        assert_eq!(g.cell(0, 99, false).src.0, 6 * 16);
    }

    #[test]
    fn layers_are_rows() {
        let g = SheetGeom::new(40, 64, 40, 32);
        assert_eq!((g.cols, g.rows), (1, 2));
        assert_eq!(g.layer(0, 0).src, (0, 0, 40, 32));
        assert_eq!(g.layer(1, 0).src, (0, 32, 40, 32));
        assert_eq!(g.layer(9, 9).src, (0, 32, 40, 32));
    }
}
