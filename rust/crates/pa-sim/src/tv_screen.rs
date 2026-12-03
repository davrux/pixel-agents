//! The engine-side parts of `shared/src/office/tvScreen.ts`: the limits, the per-tile key and the
//! frame grid. Decoding and storage are the server's (`tvTickets`, `screenFromPng`).

use pa_world::layout::TvScreenRect;

pub const TV_MAX_FRAME_W: u32 = 128;
pub const TV_MAX_FRAME_H: u32 = 96;
pub const TV_MAX_FRAMES: u32 = 48;
pub const TV_SHEET_MAX_W: u32 = 2048;
pub const TV_DEFAULT_DELAY_MS: u32 = 100;
pub const TV_MAX_DELAY_MS: u32 = 10_000;
const MAX_RECT: f64 = 4096.0;

/// `tvFrameDelay`: a GIF delay of 10 ms or less means "default" to every browser.
pub fn tv_frame_delay(ms: f64) -> u32 {
    let n = crate::tile_orientation::js_round(ms);
    if !n.is_finite() || n <= 10.0 {
        return TV_DEFAULT_DELAY_MS;
    }
    (n as u32).min(TV_MAX_DELAY_MS)
}

/// `tvScreenKey`: keyed by anchor TILE, not uid — every import mints new uids.
pub fn tv_screen_key(col: i32, row: i32) -> String {
    format!("{col},{row}")
}

/// `TV_SCREEN_KEY_RE` (`^\d{1,4},\d{1,4}$`).
pub fn is_tv_screen_key(key: &str) -> bool {
    let mut parts = key.split(',');
    let ok = |p: Option<&str>| p.is_some_and(|p| (1..=4).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()));
    ok(parts.next()) && ok(parts.next()) && parts.next().is_none()
}

/// `tvGrid`.
pub fn tv_grid(frame_w: u32, frame_h: u32, frames: u32) -> (u32, u32, u32, u32) {
    let cols = 1.max(frames.min(TV_SHEET_MAX_W / frame_w.max(1)));
    let rows = 1.max(frames.div_ceil(cols));
    (cols, rows, cols * frame_w, rows * frame_h)
}

/// `tvFrameRect`.
pub fn tv_frame_rect(i: u32, frame_w: u32, frame_h: u32, cols: u32) -> (u32, u32) {
    ((i % cols) * frame_w, (i / cols) * frame_h)
}

/// `parseTvScreenRect` for the Tiled string form `"x,y,w,h"`.
pub fn parse_tv_screen_rect(value: &str) -> Option<TvScreenRect> {
    if value.trim().is_empty() {
        return None;
    }
    let parts: Vec<&str> = value.split(',').map(str::trim).collect();
    if parts.len() != 4 {
        return None;
    }
    let mut nums = [0.0; 4];
    for (i, p) in parts.iter().enumerate() {
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let n: f64 = p.parse().ok()?;
        if n > MAX_RECT {
            return None;
        }
        nums[i] = n;
    }
    let [x, y, w, h] = nums;
    if w < 1.0 || h < 1.0 {
        return None;
    }
    Some(TvScreenRect { x, y, w, h })
}

/// `tvScreenWorldRect`: where the glass is on screen for a piece drawn at `draw` size.
pub fn tv_screen_world_rect(
    at: (f64, f64),
    draw_w: f64,
    draw_h: f64,
    art_w: f64,
    art_h: f64,
    rect: Option<&TvScreenRect>,
) -> (f64, f64, f64, f64) {
    match rect {
        Some(r) if art_w > 0.0 && art_h > 0.0 => {
            let sx = draw_w / art_w;
            let sy = draw_h / art_h;
            (at.0 + r.x * sx, at.1 + r.y * sy, r.w * sx, r.h * sy)
        }
        _ => (at.0, at.1, draw_w, draw_h),
    }
}
