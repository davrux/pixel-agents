//! Byte-exact port of `client/src/media/gifDecode.ts` (CONFERENCE-125, CONFERENCE-126,
//! EDITORS-63, SHAREDLOGIC-24).
//!
//! The decoder is two passes on purpose, exactly like the original: [`parse_gif`] only walks the
//! block structure (and skips the image data), so a caller learns how many frames there are and
//! how long each lasts before decoding anything; [`render_gif`] then composites every frame onto
//! the logical screen and hands out only the ones the caller keeps. [`decode_gif`] is the
//! convenience that keeps all of them.
//!
//! Every behaviour of the TypeScript is reproduced, including the ones that look odd, because the
//! acceptance test compares frames byte for byte against the original run under Node:
//!
//! * a missing trailer is tolerated (end of data at a block boundary ends the file), but ANY read
//!   that runs past the end inside a block fails the whole file with [`GifError::EndsEarly`]. The
//!   frames completed so far are NOT kept (the old scaffold comment said they were; the TS throws);
//! * a palette that runs off the end of the file is simply shorter, and a colour index outside the
//!   palette draws nothing;
//! * LZW tolerates a short stream (what is missing stays index 0) and ends a frame on a
//!   dictionary or stack overrun;
//! * disposal 2 clears the frame's rectangle to transparent black, 3 restores the snapshot taken
//!   just before the frame was drawn.
//!
//! Two things differ from the TS in cost, never in output (DEV-MEDIA-5). The LZW decoder keeps only
//! the indices that can land on the screen (a buffer of at most `screen_w * screen_h` bytes, where
//! the TS allocates `w*h` of the image DESCRIPTOR up front: 4 GiB for a hostile 65535x65535) and
//! stops as soon as the last of them is out; the compositing loops stop at the screen edge for the
//! same reason. `parse_gif` adds up what each descriptor would still make the decoder walk and
//! refuses a file over [`MAX_WORK_PIXELS`], so a file cannot buy unbounded CPU with tiny input.

use crate::RgbaImage;

/// Larger than any GIF anyone would put on a television, small enough to allocate.
pub const MAX_SIDE: u32 = 4096;
/// Frames in one file.
pub const MAX_FRAMES: usize = 5000;
/// Composited pixels across all frames: what keeps a pathological file finite.
pub const MAX_WORK_PIXELS: u64 = 400_000_000;
/// [`decode_gif`] keeps every frame in memory; above this many output bytes it refuses.
/// (`render_gif` has no such bound because it does not retain frames.)
pub const MAX_DECODE_ALL_BYTES: u64 = 1 << 30;

/// One composed frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GifFrame {
    /// Full-canvas RGBA after disposal of the previous frames and drawing of this one.
    pub image: RgbaImage,
    /// Delay in ms as the TS computes it (GCE value x 10, 0 without a GCE).
    pub delay_ms: u32,
}

/// GIF failures, mirroring the TS messages (`'GIF ends early'`, ...).
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum GifError {
    /// Not a GIF (`GIF87a` / `GIF89a` signature missing).
    #[error("not a GIF")]
    NotGif,
    /// A read ran past the end of the data.
    #[error("GIF ends early")]
    EndsEarly,
    /// The logical screen is not 1..=4096 on each side.
    #[error("GIF is {0}\u{d7}{1}")]
    BadDimensions(u32, u32),
    /// A block introducer that is not an image, an extension or the trailer.
    #[error("unknown GIF block 0x{0:x}")]
    UnknownBlock(u8),
    /// LZW minimum code size outside 1..=11.
    #[error("bad LZW code size")]
    BadLzwCodeSize,
    /// More than [`MAX_FRAMES`] frames.
    #[error("more than 5000 frames")]
    TooManyFrames,
    /// The file has no image at all.
    #[error("GIF has no frames")]
    NoFrames,
    /// `frames * width * height` over [`MAX_WORK_PIXELS`], or (in `decode_gif`) the decoded
    /// frames would not fit [`MAX_DECODE_ALL_BYTES`].
    #[error("GIF is too large to decode")]
    TooLarge,
}

/// One image of the file as the block walk found it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameInfo {
    /// Left edge on the logical screen.
    pub left: u32,
    /// Top edge on the logical screen.
    pub top: u32,
    /// Width of the image.
    pub width: u32,
    /// Height of the image.
    pub height: u32,
    /// Rows are stored in the four interlace passes.
    pub interlaced: bool,
    /// RGB triples; the local palette if there is one, else the global one. May be short.
    pub palette: Vec<u8>,
    /// Transparent colour index, or `None`.
    pub transparent: Option<u8>,
    /// Disposal method 0..=7.
    pub disposal: u8,
    /// In ms, as the file states it (1/100 s units x 10); 0 when absent.
    pub delay: u32,
    /// LZW minimum code size (1..=11).
    pub min_code_size: u8,
    /// The image data sub-blocks as `[start, end)` ranges into the file.
    pub chunks: Vec<(usize, usize)>,
}

/// The block structure of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedGif {
    /// Logical screen width.
    pub width: u32,
    /// Logical screen height.
    pub height: u32,
    /// Every image, in file order.
    pub frames: Vec<FrameInfo>,
}

/// `isGif`: the six-byte signature.
pub fn is_gif(bytes: &[u8]) -> bool {
    bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a")
}

struct Reader<'a> {
    bytes: &'a [u8],
    p: usize,
}

impl Reader<'_> {
    fn u8(&mut self) -> Result<u8, GifError> {
        let b = *self.bytes.get(self.p).ok_or(GifError::EndsEarly)?;
        self.p += 1;
        Ok(b)
    }

    fn u16(&mut self) -> Result<u32, GifError> {
        let lo = self.u8()? as u32;
        let hi = self.u8()? as u32;
        Ok(lo | (hi << 8))
    }

    /// `bytes.slice(p, p + n)` of a typed array: clamped, never an error, and the cursor moves
    /// by the full `n` even when the data is shorter.
    fn take_clamped(&mut self, n: usize) -> Vec<u8> {
        let len = self.bytes.len();
        let start = self.p.min(len);
        let end = self.p.saturating_add(n).min(len);
        self.p = self.p.saturating_add(n);
        self.bytes[start..end].to_vec()
    }

    fn skip_sub_blocks(&mut self) -> Result<(), GifError> {
        loop {
            let n = self.u8()?;
            if n == 0 {
                return Ok(());
            }
            self.p = self.p.saturating_add(n as usize);
        }
    }
}

/// `parseGif`: walks the blocks, skipping the image data.
pub fn parse_gif(bytes: &[u8]) -> Result<ParsedGif, GifError> {
    if !is_gif(bytes) {
        return Err(GifError::NotGif);
    }
    let mut r = Reader { bytes, p: 6 };
    let width = r.u16()?;
    let height = r.u16()?;
    if width < 1 || height < 1 || width > MAX_SIDE || height > MAX_SIDE {
        return Err(GifError::BadDimensions(width, height));
    }
    let packed = r.u8()?;
    r.u8()?; // background colour index: browsers clear to transparent, not to this
    r.u8()?; // pixel aspect
    let mut global = Vec::new();
    if packed & 0x80 != 0 {
        let n = 3 * (1usize << ((packed & 7) + 1));
        global = r.take_clamped(n);
    }

    let mut frames: Vec<FrameInfo> = Vec::new();
    // The graphic control extension applies to the NEXT image only.
    let mut gce_transparent: Option<u8> = None;
    let mut gce_disposal = 0u8;
    let mut gce_delay = 0u32;
    loop {
        if r.p >= bytes.len() {
            break; // a missing trailer is common; what came before still plays
        }
        let block = r.u8()?;
        if block == 0x3b {
            break;
        }
        if block == 0x21 {
            let label = r.u8()?;
            if label == 0xf9 {
                let size = r.u8()? as usize;
                let start = r.p;
                let flags = r.u8()?;
                let delay = r.u16()?;
                let t_index = r.u8()?;
                r.p = start + size;
                r.skip_sub_blocks()?;
                gce_transparent = if flags & 1 != 0 { Some(t_index) } else { None };
                gce_disposal = (flags >> 2) & 7;
                gce_delay = delay * 10;
            } else {
                r.skip_sub_blocks()?;
            }
            continue;
        }
        if block != 0x2c {
            return Err(GifError::UnknownBlock(block));
        }
        let left = r.u16()?;
        let top = r.u16()?;
        let w = r.u16()?;
        let h = r.u16()?;
        let f = r.u8()?;
        let mut palette = global.clone();
        if f & 0x80 != 0 {
            let n = 3 * (1usize << ((f & 7) + 1));
            palette = r.take_clamped(n);
        }
        let min_code_size = r.u8()?;
        if !(1..=11).contains(&min_code_size) {
            return Err(GifError::BadLzwCodeSize);
        }
        let mut chunks = Vec::new();
        loop {
            let n = r.u8()? as usize;
            if n == 0 {
                break;
            }
            chunks.push((r.p, (r.p + n).min(bytes.len())));
            r.p += n;
        }
        frames.push(FrameInfo {
            left,
            top,
            width: w,
            height: h,
            interlaced: f & 0x40 != 0,
            palette,
            transparent: gce_transparent,
            disposal: gce_disposal,
            delay: gce_delay,
            min_code_size,
            chunks,
        });
        gce_transparent = None;
        gce_disposal = 0;
        gce_delay = 0;
        if frames.len() > MAX_FRAMES {
            return Err(GifError::TooManyFrames);
        }
    }
    if frames.is_empty() {
        return Err(GifError::NoFrames);
    }
    if frames.len() as u64 * width as u64 * height as u64 > MAX_WORK_PIXELS {
        return Err(GifError::TooLarge);
    }
    // The LZW work: an image descriptor wider than the screen makes each visible row longer than
    // the screen, and the decoder still has to walk it. Bounded by the same budget, so a file that
    // fits the screen costs what it always did and a 65535-wide descriptor on a 1x1 screen is
    // refused instead of burning seconds per frame.
    let lzw_work: u64 = frames
        .iter()
        .map(|f| lzw_pixels(f, width as usize, height as usize))
        .sum();
    if lzw_work > MAX_WORK_PIXELS {
        return Err(GifError::TooLarge);
    }
    Ok(ParsedGif {
        width,
        height,
        frames,
    })
}

/// How many stored rows of a frame, counted from the first, hold at least one pixel that lands on
/// the logical screen: every row after the last visible one is dropped by the compositor, so
/// nothing needs to decode them. Interlaced images store their rows out of display order, so the
/// answer is the last STORED row whose display row is visible.
fn rows_needed(f: &FrameInfo, screen_w: usize, screen_h: usize) -> usize {
    let (fh, top, left) = (f.height as usize, f.top as usize, f.left as usize);
    if top >= screen_h || left >= screen_w {
        return 0;
    }
    if !f.interlaced {
        return fh.min(screen_h - top);
    }
    deinterlace_rows(fh)
        .iter()
        .rposition(|&y| top + y < screen_h)
        .map_or(0, |r| r + 1)
}

/// The pixels the LZW decoder has to produce for a frame: the visible rows at the frame's own
/// stride. What `parse_gif` adds up to bound the work of a file.
fn lzw_pixels(f: &FrameInfo, screen_w: usize, screen_h: usize) -> u64 {
    rows_needed(f, screen_w, screen_h) as u64 * f.width as u64
}

/// LZW-decodes one frame's indices, keeping only the ones that can land on the screen.
///
/// The result is `rows * cols` bytes, row-major, where `rows` is [`rows_needed`] and `cols` the
/// number of columns inside the screen: index `r * cols + c` is the TS's `out[r * fw + c]`.
/// Tolerant of a short stream, as browsers are: what is missing stays index 0 (the TS allocates
/// `w*h` zeroes first, which for a hostile descriptor is gigabytes; here the buffer is bounded by
/// the screen, 4096 x 4096 at most, and the decoder stops as soon as the last visible index is out).
fn lzw(bytes: &[u8], frame: &FrameInfo, cols: usize, rows: usize) -> Vec<u8> {
    let fw = frame.width as usize;
    let total = fw * frame.height as usize;
    // Producing more than this is wasted: it is all dropped.
    let limit = (rows * fw).min(total);
    let mut out: Vec<u8> = vec![0; rows * cols];
    let min = frame.min_code_size as u32;
    let clear: u32 = 1 << min;
    let eoi = clear + 1;
    let mut prefix = [0u16; 4096];
    let mut suffix = [0u8; 4096];
    let mut stack = [0u8; 4097];
    let mut code_size = min + 1;
    let mut code_mask: u32 = (1 << code_size) - 1;
    let mut next: u32 = clear + 2;
    let mut prev: i32 = -1;
    let mut first: u8 = 0;
    // Position in the TS's `out`, kept as a stored row and a column so no division is needed.
    let mut o: usize = 0;
    let (mut r, mut c) = (0usize, 0usize);
    let mut bits: u32 = 0;
    let mut datum: u32 = 0;
    // `put` mirrors `out[o++] = v` on a typed array of length `total` (a write past the end is
    // silently dropped, only reachable with a zero-area image), keeping just the visible columns.
    macro_rules! put {
        ($v:expr) => {{
            if o < limit {
                if c < cols {
                    out[r * cols + c] = $v;
                }
                c += 1;
                if c == fw {
                    c = 0;
                    r += 1;
                }
            }
            o += 1;
        }};
    }
    'outer: for &(start, end) in &frame.chunks {
        for &byte in &bytes[start..end] {
            datum |= (byte as u32) << bits;
            bits += 8;
            while bits >= code_size {
                let mut code = datum & code_mask;
                datum >>= code_size;
                bits -= code_size;
                if code == clear {
                    code_size = min + 1;
                    code_mask = (1 << code_size) - 1;
                    next = clear + 2;
                    prev = -1;
                    continue;
                }
                if code == eoi {
                    break 'outer;
                }
                if prev == -1 {
                    if code >= clear {
                        continue; // garbage before the first literal
                    }
                    put!(code as u8);
                    first = code as u8;
                    prev = code as i32;
                    if o >= limit {
                        break 'outer;
                    }
                    continue;
                }
                let in_code = code;
                let mut sp = 0usize;
                if code >= next {
                    // The KwKwK case: the code being defined right now.
                    stack[sp] = first;
                    sp += 1;
                    code = prev as u32;
                }
                while code >= clear {
                    if code >= 4096 || sp >= 4096 {
                        break 'outer;
                    }
                    stack[sp] = suffix[code as usize];
                    sp += 1;
                    code = prefix[code as usize] as u32;
                }
                first = code as u8;
                stack[sp] = code as u8;
                sp += 1;
                if next < 4096 {
                    prefix[next as usize] = prev as u16;
                    suffix[next as usize] = first;
                    next += 1;
                    if (next & code_mask) == 0 && next < 4096 {
                        code_size += 1;
                        code_mask = (1 << code_size) - 1;
                    }
                }
                prev = in_code as i32;
                while sp > 0 {
                    sp -= 1;
                    put!(stack[sp]);
                    if o >= limit {
                        break 'outer;
                    }
                }
            }
        }
    }
    out
}

/// The display row an interlaced image's n-th stored row belongs to (passes of 8, 8, 4, 2).
fn deinterlace_rows(h: usize) -> Vec<usize> {
    let mut rows = Vec::with_capacity(h);
    for (start, step) in [(0usize, 8usize), (4, 8), (2, 4), (1, 2)] {
        let mut y = start;
        while y < h {
            rows.push(y);
            y += step;
        }
    }
    rows
}

/// `renderGif`: composites every frame onto the logical screen, in order, and hands out the ones
/// `keep` accepts as straight RGBA of the full screen size (alpha is 0 or 255).
///
/// Disposal follows what browsers do: 2 clears the frame's rectangle to TRANSPARENT (not to the
/// background colour, which every engine ignores), 3 restores what was there before it was drawn.
pub fn render_gif(
    gif: &ParsedGif,
    bytes: &[u8],
    mut keep: impl FnMut(usize) -> bool,
    mut on_frame: impl FnMut(usize, &[u8]),
) {
    let (w, h) = (gif.width as usize, gif.height as usize);
    let mut screen = vec![0u8; w * h * 4];
    for (i, f) in gif.frames.iter().enumerate() {
        let (fw, fh) = (f.width as usize, f.height as usize);
        let (left, top) = (f.left as usize, f.top as usize);
        // Columns past the screen edge are dropped, so the loops stop there.
        let cols = fw.min(w.saturating_sub(left));
        let rows = rows_needed(f, w, h);
        // Disposal 3 restores what was under the image. Drawing and disposal 2 only ever touch the
        // image's rectangle clipped to the screen, so that is all that needs saving (a 4096 x 4096
        // screen otherwise costs a second 64 MiB copy per frame), and the last frame is never restored.
        let rect_rows = if f.top as usize >= h {
            0
        } else {
            fh.min(h - top)
        };
        let saved = if f.disposal == 3 && i + 1 < gif.frames.len() && cols > 0 && rect_rows > 0 {
            let mut v = Vec::with_capacity(cols * rect_rows * 4);
            for y in top..top + rect_rows {
                v.extend_from_slice(&screen[(y * w + left) * 4..(y * w + left + cols) * 4]);
            }
            Some(v)
        } else {
            None
        };
        let idx = lzw(bytes, f, cols, rows);
        let row_map = if f.interlaced && rows > 0 {
            Some(deinterlace_rows(fh))
        } else {
            None
        };
        // Every row after `rows` is below the screen, so there is nothing to visit.
        for r in 0..rows {
            let y = top + row_map.as_ref().map_or(r, |m| m[r]);
            if y >= h {
                continue;
            }
            for c in 0..cols {
                let ci = idx[r * cols + c];
                if Some(ci) == f.transparent || ci as usize * 3 + 2 >= f.palette.len() {
                    continue;
                }
                let d = (y * w + left + c) * 4;
                let p = ci as usize * 3;
                screen[d] = f.palette[p];
                screen[d + 1] = f.palette[p + 1];
                screen[d + 2] = f.palette[p + 2];
                screen[d + 3] = 255;
            }
        }
        if keep(i) {
            on_frame(i, &screen);
        }
        if f.disposal == 2 {
            let x1 = (left + fw).min(w);
            if left < x1 {
                for y in top..(top + fh).min(h) {
                    screen[(y * w + left) * 4..(y * w + x1) * 4].fill(0);
                }
            }
        } else if let (3, Some(s)) = (f.disposal, saved) {
            for (k, row) in s.chunks_exact(cols * 4).enumerate() {
                let d = ((top + k) * w + left) * 4;
                screen[d..d + cols * 4].copy_from_slice(row);
            }
        }
    }
}

/// Decodes every frame. Frames are full-canvas; a file whose decoded frames would exceed
/// [`MAX_DECODE_ALL_BYTES`] is refused with [`GifError::TooLarge`] (use [`parse_gif`] and
/// [`render_gif`] to stream a big one).
pub fn decode_gif(bytes: &[u8]) -> Result<Vec<GifFrame>, GifError> {
    let gif = parse_gif(bytes)?;
    let per = gif.width as u64 * gif.height as u64 * 4;
    if per * gif.frames.len() as u64 > MAX_DECODE_ALL_BYTES {
        return Err(GifError::TooLarge);
    }
    let mut out: Vec<GifFrame> = Vec::with_capacity(gif.frames.len());
    render_gif(
        &gif,
        bytes,
        |_| true,
        |i, rgba| {
            out.push(GifFrame {
                image: RgbaImage {
                    width: gif.width,
                    height: gif.height,
                    pixels: rgba.to_vec(),
                },
                delay_ms: gif.frames[i].delay,
            });
        },
    );
    Ok(out)
}
