//! Stage geometry (conference.md 4.9, CONFERENCE-102).

/// Gap between tiles, px.
pub const GRID_GAP: f32 = 8.0;
/// Stage padding, px.
pub const GRID_PAD: f32 = 8.0;
/// Minimum tile width, px.
pub const MIN_TILE_W: f32 = 120.0;

/// The column count of the grid for `tiles` tiles in a stage of `width` x `height` px (the stage's
/// client size; the padding is taken off here). Tries every column count and keeps the one that makes
/// the 16:9 tiles biggest; the first of equals wins. `None` for nothing to lay out.
pub fn grid_layout(tiles: usize, width: f32, height: f32) -> Option<(usize, f32)> {
    let w = width - GRID_PAD * 2.0;
    let h = height - GRID_PAD * 2.0;
    if tiles == 0 || w <= 0.0 || h <= 0.0 {
        return None;
    }
    let mut best_w = 0.0f32;
    let mut best_cols = 1usize;
    for cols in 1..=tiles {
        let rows = tiles.div_ceil(cols);
        let tw = ((w - GRID_GAP * (cols as f32 - 1.0)) / cols as f32)
            .min(((h - GRID_GAP * (rows as f32 - 1.0)) / rows as f32) * (16.0 / 9.0));
        if tw > best_w {
            best_w = tw;
            best_cols = cols;
        }
    }
    // Floor, so `cols` tiles plus their gaps can never round up past the stage and wrap early.
    Some((best_cols, MIN_TILE_W.max(best_w.floor())))
}

/// Grid column choice (CONFERENCE-102); 1 for an empty or degenerate stage.
pub fn grid_columns(tiles: usize, width: f32, height: f32) -> usize {
    grid_layout(tiles, width, height).map_or(1, |l| l.0)
}

/// The tile width of the grid (CONFERENCE-102): `max(120, floor(best))`.
pub fn grid_tile_width(tiles: usize, width: f32, height: f32) -> f32 {
    grid_layout(tiles, width, height).map_or(MIN_TILE_W, |l| l.1)
}

/// Where tile `i` of `n` goes in the stage rectangle's own coordinates (origin top-left of the
/// stage), rows wrapped and centred as the flex stage does: returns `(x, y, w, h)`.
pub fn grid_cell(i: usize, n: usize, width: f32, height: f32) -> (f32, f32, f32, f32) {
    let (cols, tw) = grid_layout(n, width, height).unwrap_or((1, MIN_TILE_W));
    let th = tw * 9.0 / 16.0;
    let rows = n.div_ceil(cols).max(1);
    let (row, col) = (i / cols, i % cols);
    let in_row = if row + 1 == rows && !n.is_multiple_of(cols) {
        n % cols
    } else {
        cols
    };
    let row_w = in_row as f32 * tw + (in_row as f32 - 1.0) * GRID_GAP;
    let total_h = rows as f32 * th + (rows as f32 - 1.0) * GRID_GAP;
    let x0 = ((width - row_w) / 2.0).max(GRID_PAD);
    let y0 = ((height - total_h) / 2.0).max(GRID_PAD);
    (
        x0 + col as f32 * (tw + GRID_GAP),
        y0 + row as f32 * (th + GRID_GAP),
        tw,
        th,
    )
}
