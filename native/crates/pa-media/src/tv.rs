//! The television picture packer, its geometry and its playback clock.
//!
//! TS: `shared/src/office/tvScreen.ts` (geometry, bounds), `client/src/media/tvPicture.ts` (the
//! packer), `client/src/render/tvScreens.ts` (playback). SHAREDLOGIC-23, SHAREDLOGIC-24,
//! CONFERENCE-120..129, EDITORS-62..64.
//!
//! [`pack_picture`] does CPU-heavy work (decode, composite, resample, encode). It never spawns a
//! thread; CONFERENCE-129 requires the caller to run it off the UI thread.

use crate::gif;
use crate::png::encode_png;
use crate::resize::{scale_pixels, scale_to};
use crate::still::decode_still;
use crate::{MediaError, RgbaImage};

/// Input size cap (50 MiB): a bigger file is refused before it is read.
pub const MAX_INPUT_BYTES: usize = 50 * 1024 * 1024;
/// Max frame width.
pub const MAX_FRAME_W: u32 = 128;
/// Max frame height.
pub const MAX_FRAME_H: u32 = 96;
/// Max frames after thinning.
pub const MAX_FRAMES: usize = 48;
/// The packed sheet is never wider than this.
pub const SHEET_MAX_W: u32 = 2048;
/// Delay shown for a frame of 10 ms or less, and for a still.
pub const DEFAULT_DELAY_MS: u32 = 100;
/// One frame never lasts longer than this.
pub const MAX_DELAY_MS: u32 = 10_000;
/// Cap on a thinned frame's summed delay (`Math.min(sum, 65_535)`).
pub const MAX_SUMMED_DELAY_MS: u64 = 65_535;
/// The header carrying the upload metadata (lower case).
pub const UPLOAD_HEADER: &str = "x-pixel-tv";
/// The server refuses a header longer than this.
pub const MAX_HEADER_BYTES: usize = 2048;
/// Bound on a screen rect number.
const MAX_RECT: f64 = 4096.0;

/// A packed picture ready for `POST /tv/screen`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackedTv {
    /// The grid as PNG bytes (8-bit RGBA, non-interlaced).
    pub png: Vec<u8>,
    /// Frame width.
    pub frame_w: u32,
    /// Frame height.
    pub frame_h: u32,
    /// Per-frame delays in ms (summed when thinned).
    pub delays: Vec<u32>,
}

impl PackedTv {
    /// The value of the `x-pixel-tv` upload header: `JSON.stringify({ticket, frameW, frameH,
    /// delays})` with the keys in that order and no spaces.
    pub fn upload_header(&self, ticket: &str) -> String {
        let mut s = String::from("{\"ticket\":");
        json_string(&mut s, ticket);
        s.push_str(&format!(
            ",\"frameW\":{},\"frameH\":{},\"delays\":[",
            self.frame_w, self.frame_h
        ));
        for (i, d) in self.delays.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            s.push_str(&d.to_string());
        }
        s.push_str("]}");
        s
    }
}

/// `JSON.stringify` of a string (well-formed: U+2028/2029 stay literal).
pub fn json_string(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// JavaScript's `Math.round`: nearest integer, ties toward +infinity.
fn js_round(x: f64) -> f64 {
    let f = x.floor();
    if x - f >= 0.5 { f + 1.0 } else { f }
}

/// `fitFrame(w, h)`: fit inside 128x96 keeping the aspect, never scaling up.
pub fn fit_frame(w: u32, h: u32) -> (u32, u32) {
    let (wf, hf) = (w as f64, h as f64);
    let s = 1.0f64
        .min(MAX_FRAME_W as f64 / wf)
        .min(MAX_FRAME_H as f64 / hf);
    let fw = js_round(wf * s).max(1.0);
    let fh = js_round(hf * s).max(1.0);
    (fw as u32, fh as u32)
}

/// The packed sheet's layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TvGrid {
    /// Frames per row.
    pub cols: u32,
    /// Rows.
    pub rows: u32,
    /// `cols * frame_w`.
    pub width: u32,
    /// `rows * frame_h`.
    pub height: u32,
}

/// `tvGrid(frameW, frameH, frames)`: row-major, as many per row as fit in 2048 px.
pub fn tv_grid(frame_w: u32, frame_h: u32, frames: usize) -> TvGrid {
    let per_row = (SHEET_MAX_W / frame_w.max(1)) as usize;
    let cols = frames.min(per_row).max(1);
    let rows = frames.div_ceil(cols).max(1);
    TvGrid {
        cols: cols as u32,
        rows: rows as u32,
        width: (cols as u64 * frame_w as u64) as u32,
        height: (rows as u64 * frame_h as u64) as u32,
    }
}

/// `tvFrameRect(i, frameW, frameH, cols)`: where frame `i` sits in the sheet, `(x, y)`. A `cols`
/// of 0 is treated as 1 (the TS yields NaN for it, which no caller can use).
pub fn tv_frame_rect(i: usize, frame_w: u32, frame_h: u32, cols: u32) -> (u32, u32) {
    let cols = cols.max(1) as usize;
    (
        ((i % cols) as u64 * frame_w as u64) as u32,
        ((i / cols) as u64 * frame_h as u64) as u32,
    )
}

/// `tvFrameDelay(ms)`: `n = round(Number(ms))`; non-finite or `n <= 10` is 100, else
/// `min(n, 10000)`. The caller turns whatever it holds into a number the way `Number()` would.
pub fn tv_frame_delay(raw: f64) -> u32 {
    let n = js_round(raw);
    if !n.is_finite() || n <= 10.0 {
        DEFAULT_DELAY_MS
    } else {
        n.min(MAX_DELAY_MS as f64) as u32
    }
}

/// `thinFrames(delays, max)` for delays that may not be numbers (NaN allowed): which source
/// frames to keep and the delay each lasts. With more frames than `max`, kept frame `k` is source
/// index `floor(k*n/max)` and lasts the SUM of `tv_frame_delay` over the frames it stands in for,
/// capped at 65 535 (the server clamps it to 10 000 again, which is reproduced downstream).
pub fn thin_frames_f64(delays: &[f64], max: usize) -> (Vec<usize>, Vec<u32>) {
    let n = delays.len();
    if n <= max {
        return (
            (0..n).collect(),
            delays.iter().map(|&d| tv_frame_delay(d)).collect(),
        );
    }
    let keep: Vec<usize> = (0..max).map(|k| k * n / max).collect();
    let out = keep
        .iter()
        .enumerate()
        .map(|(k, &start)| {
            let end = if k + 1 < keep.len() { keep[k + 1] } else { n };
            let sum: u64 = (start..end).map(|i| tv_frame_delay(delays[i]) as u64).sum();
            sum.min(MAX_SUMMED_DELAY_MS) as u32
        })
        .collect();
    (keep, out)
}

/// [`thin_frames_f64`] for GIF delays.
pub fn thin_frames(delays: &[u32], max: usize) -> (Vec<usize>, Vec<u32>) {
    let f: Vec<f64> = delays.iter().map(|&d| d as f64).collect();
    thin_frames_f64(&f, max)
}

/// The `TvScreenRect` tile property: the glass inside the art, in art pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TvScreenRect {
    /// x in the art.
    pub x: f64,
    /// y in the art.
    pub y: f64,
    /// w.
    pub w: f64,
    /// h.
    pub h: f64,
}

/// `parseTvScreenRect` for the string form `"x,y,w,h"`: parts are trimmed and must be ASCII
/// digits only. Anything malformed, empty or degenerate is `None` (the whole piece is the glass).
pub fn parse_tv_screen_rect(s: &str) -> Option<TvScreenRect> {
    if is_js_blank(s) {
        return None;
    }
    let parts: Vec<&str> = s.split(',').map(js_trim).collect();
    if parts.len() != 4 {
        return None;
    }
    let mut n = [f64::NAN; 4];
    for (slot, p) in n.iter_mut().zip(&parts) {
        if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) {
            *slot = p.parse::<f64>().unwrap_or(f64::INFINITY);
        }
    }
    parse_tv_screen_rect_nums(n[0], n[1], n[2], n[3])
}

/// `parseTvScreenRect` for four numbers (the object form, after each part went through
/// `typeof p === 'number' || /^\d+$/` to a number or NaN): integers in 0..=4096, `w` and `h` at
/// least 1.
pub fn parse_tv_screen_rect_nums(x: f64, y: f64, w: f64, h: f64) -> Option<TvScreenRect> {
    let ok = |v: f64| v.is_finite() && v.fract() == 0.0 && (0.0..=MAX_RECT).contains(&v);
    if ![x, y, w, h].into_iter().all(ok) || w < 1.0 || h < 1.0 {
        return None;
    }
    Some(TvScreenRect { x, y, w, h })
}

/// JS `String.prototype.trim` whitespace (WhiteSpace and LineTerminator of ECMA-262).
fn is_js_ws(c: char) -> bool {
    matches!(
        c,
        '\u{9}'
            | '\u{a}'
            | '\u{b}'
            | '\u{c}'
            | '\u{d}'
            | '\u{20}'
            | '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_ws)
}

fn is_js_blank(s: &str) -> bool {
    js_trim(s).is_empty()
}

/// `tvScreenWorldRect(at, drawW, drawH, artW, artH, rect)`: the glass in WORLD px as
/// `(x, y, w, h)`. A resized placement scales its glass with it. No rect, or art with no area,
/// means the whole drawn piece.
pub fn tv_screen_world_rect(
    at_x: f64,
    at_y: f64,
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
            (at_x + r.x * sx, at_y + r.y * sy, r.w * sx, r.h * sy)
        }
        _ => (at_x, at_y, draw_w, draw_h),
    }
}

/// `tvScreenKey(col, row)`.
pub fn tv_screen_key(col: i32, row: i32) -> String {
    format!("{col},{row}")
}

/// `TV_SCREEN_KEY_RE = /^\d{1,4},\d{1,4}$/`.
pub fn is_tv_screen_key(s: &str) -> bool {
    let Some((a, b)) = s.split_once(',') else {
        return false;
    };
    let ok = |p: &str| (1..=4).contains(&p.len()) && p.bytes().all(|c| c.is_ascii_digit());
    ok(a) && ok(b)
}

/// Playback, step 1: columns of the loaded picture, `max(1, floor(texW / frameW))`.
pub fn playback_cols(tex_w: u32, frame_w: u32) -> u32 {
    (tex_w / frame_w.max(1)).max(1)
}

/// Playback, step 2: how many frames can be shown,
/// `max(1, min(delays, cols*rows))`, so a picture never slices past its image.
pub fn playback_frames(tex_w: u32, tex_h: u32, frame_w: u32, frame_h: u32, delays: usize) -> usize {
    let cols = playback_cols(tex_w, frame_w) as usize;
    let rows = ((tex_h / frame_h.max(1)) as usize).max(1);
    delays.min(cols * rows).max(1)
}

/// Playback, step 3 (the clock): the frame shown `elapsed_ms` after a television first showed
/// its picture. Fewer than two delays, or a zero total, always shows frame 0. A negative elapsed
/// time shows frame 0 as well (JS `%` keeps the sign).
pub fn tv_frame_at(delays: &[u32], elapsed_ms: f64) -> usize {
    let total: u64 = delays.iter().map(|&d| d as u64).sum();
    if delays.len() < 2 || total == 0 {
        return 0;
    }
    let mut t = elapsed_ms % total as f64;
    let mut f = 0usize;
    while f < delays.len() - 1 && t >= delays[f] as f64 {
        t -= delays[f] as f64;
        f += 1;
    }
    f
}

/// [`pack_picture`] for a file on disk: the 50 MiB gate runs on the file's LENGTH, before a byte is
/// read, and the read itself is capped one byte past the limit so a file that grows (or a special
/// file that reports no length) cannot slip past it. Run it off the UI thread like `pack_picture`.
///
/// The caller does not need its own size check; if it already holds the bytes (a drop target, a
/// clipboard) it calls [`pack_picture`], whose gate then runs on a buffer that already exists, so
/// whoever fills that buffer must bound the read the same way (`Read::take(MAX_INPUT_BYTES + 1)`).
pub fn pack_picture_file(path: &std::path::Path, mime: &str) -> Result<PackedTv, MediaError> {
    use std::io::Read;
    let io = |e: std::io::Error| MediaError::Decode(format!("could not read the file: {e}"));
    let file = std::fs::File::open(path).map_err(io)?;
    let len = file.metadata().map_err(io)?.len();
    if len > MAX_INPUT_BYTES as u64 {
        return Err(MediaError::TooLarge(
            usize::try_from(len).unwrap_or(usize::MAX),
        ));
    }
    let mut bytes = Vec::with_capacity(len as usize);
    file.take(MAX_INPUT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(io)?;
    pack_picture(&bytes, mime)
}

/// Packs a picture (a GIF by signature, else any decodable still) into the frame grid and the
/// delays a television accepts.
///
/// `mime` is accepted for symmetry with the TypeScript (`file.type`) and ignored: both formats
/// are recognised by their bytes. Errors carry the dialog's own messages
/// ([`MediaError::TooLarge`], [`MediaError::Unsupported`], or the GIF decoder's message).
///
/// The size gate here runs on a slice the caller has ALREADY read: a caller that starts from a path
/// uses [`pack_picture_file`], which refuses on the file's length first.
pub fn pack_picture(bytes: &[u8], mime: &str) -> Result<PackedTv, MediaError> {
    let _ = mime;
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(MediaError::TooLarge(bytes.len()));
    }
    if gif::is_gif(bytes) {
        return pack_gif(bytes);
    }
    let still = decode_still(bytes)?;
    let (fw, fh) = fit_frame(still.width, still.height);
    let delays = vec![tv_frame_delay(0.0)];
    let grid = tv_grid(fw, fh, 1);
    let mut sheet = RgbaImage::new(grid.width, grid.height);
    blit(&mut sheet, &scale_to(&still, fw, fh), 0, 0);
    finish(&mut sheet, fw, fh, delays)
}

fn pack_gif(bytes: &[u8]) -> Result<PackedTv, MediaError> {
    let parsed = gif::parse_gif(bytes)?;
    let raw: Vec<u32> = parsed.frames.iter().map(|f| f.delay).collect();
    let (keep, delays) = thin_frames(&raw, MAX_FRAMES);
    let mut slot = vec![usize::MAX; parsed.frames.len()];
    for (k, &src) in keep.iter().enumerate() {
        slot[src] = k;
    }
    let (fw, fh) = fit_frame(parsed.width, parsed.height);
    let grid = tv_grid(fw, fh, delays.len());
    let mut sheet = RgbaImage::new(grid.width, grid.height);
    gif::render_gif(
        &parsed,
        bytes,
        |i| slot[i] != usize::MAX,
        |i, rgba| {
            let (x, y) = tv_frame_rect(slot[i], fw, fh, grid.cols);
            blit(
                &mut sheet,
                &scale_pixels(rgba, parsed.width, parsed.height, fw, fh),
                x,
                y,
            );
        },
    );
    finish(&mut sheet, fw, fh, delays)
}

fn blit(dst: &mut RgbaImage, src: &RgbaImage, x: u32, y: u32) {
    for row in 0..src.height as usize {
        let d = ((y as usize + row) * dst.width as usize + x as usize) * 4;
        let s = row * src.width as usize * 4;
        dst.pixels[d..d + src.width as usize * 4]
            .copy_from_slice(&src.pixels[s..s + src.width as usize * 4]);
    }
}

/// A 2D canvas stores premultiplied colour, so a fully transparent pixel comes out as `0,0,0,0`
/// whatever colour the picture hid under it; the sheet does the same (and compresses better).
fn clear_transparent(sheet: &mut RgbaImage) {
    for px in sheet.pixels.chunks_exact_mut(4) {
        if px[3] == 0 {
            px[..3].fill(0);
        }
    }
}

fn finish(
    sheet: &mut RgbaImage,
    fw: u32,
    fh: u32,
    delays: Vec<u32>,
) -> Result<PackedTv, MediaError> {
    clear_transparent(sheet);
    Ok(PackedTv {
        png: encode_png(sheet)?,
        frame_w: fw,
        frame_h: fh,
        delays,
    })
}
