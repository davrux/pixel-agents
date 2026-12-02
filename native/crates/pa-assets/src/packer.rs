//! CPU-side runtime atlas packing that reproduces `client/src/render/sprites.ts` (RENDER-14).
//!
//! The decision where a picture goes is made here; pa-render owns only the GPU side of a page (a
//! texture and a sub-rect write) and keeps no pixel. This module keeps none either: it remembers a
//! digest per packed picture, never the pixels.
//!
//! The contract is `sprites.ts`'s, rule by rule:
//!
//! 1. **A transparent gutter** round every frame, so sampling at a fractional zoom can never reach
//!    a neighbour. The TS reserves one pixel; so does this. A frame cut out of a baked sheet may
//!    take its gutter from the sheet instead ([`Border::FromSource`]): those sheets are authored
//!    with a gap of two pixels and one pixel of extruded edge, and the TS drew them straight out of
//!    the sheet, so the extrusion was what a neighbouring texel read. Copying it keeps that.
//! 2. **Space is bounded by content.** The same pixels always resolve to the frame that already
//!    holds them (the TS's `byContent`), so a re-broadcast avatar or a rebuilt catalog costs
//!    nothing. Here that holds for every kind of picture, which the TS only guaranteed for pixel
//!    arrays (a sheet cell packed from an image was never deduplicated, so a re-announced
//!    `characterSpritesLoaded` grew the atlas by one copy of every cell it had drawn).
//! 3. **Nothing is ever evicted.** A static keeps its frame until the layout changes, so reusing an
//!    evicted rectangle would silently repaint a wall as a chair.
//! 4. **Pages are bounded** ([`DEFAULT_MAX_PAGES`], the TS had four). Past the cap [`AtlasPacker::pack_frame`]
//!    answers `None` and the caller draws nothing. The TS answered Phaser's white quad for a cell
//!    and its own texture for a pixel array; neither exists natively (DEV-ASSETS-3).

use std::collections::HashMap;

use etagere::{AtlasAllocator, size2};
use pa_media::RgbaImage;
use sha2::{Digest, Sha256};

use crate::{AtlasRef, PageUpload};

/// Page edge in px (`PAGE`).
pub const PAGE_SIZE: u32 = 1024;
/// Gutter in px (`PAD`).
pub const GUTTER: u32 = 1;
/// Default page cap. The TS's `MAX_PAGES` is 4; the extra room is for world text, which shares
/// this packer natively (the TS drew labels from the DOM).
pub const DEFAULT_MAX_PAGES: usize = 8;

/// Where a frame's one-pixel gutter comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Border {
    /// Transparent (`PAD` in the TS): sheet cells of characters, pets, effects, vehicles, and
    /// pictures packed whole.
    #[default]
    Transparent,
    /// The pixels round the cell in its source (the sheet's own extruded edge); transparent where
    /// the source ends. Only meaningful for an untransformed cell.
    FromSource,
}

/// What to pack: a rectangle of an image, optionally mirrored and shifted down.
#[derive(Debug, Clone, Copy)]
pub struct FrameSource<'a> {
    /// The image.
    pub image: &'a RgbaImage,
    /// Source rect `(x, y, w, h)` (`atlasFromImage`'s `src`).
    pub rect: (u32, u32, u32, u32),
    /// Write the cell flipped horizontally (a sheet with no left row gets one this way).
    pub mirror: bool,
    /// Write the cell this many px lower in its own box and clip what falls out of the bottom
    /// (the seated placeholder).
    pub shift_y: u32,
    /// The gutter.
    pub border: Border,
}

impl<'a> FrameSource<'a> {
    /// A plain cell: no flip, no shift, transparent gutter.
    pub fn cell(image: &'a RgbaImage, rect: (u32, u32, u32, u32)) -> Self {
        Self {
            image,
            rect,
            mirror: false,
            shift_y: 0,
            border: Border::Transparent,
        }
    }
}

struct Page {
    alloc: AtlasAllocator,
}

/// CPU packing reproducing `sprites.ts`: gutter, bounded pages, never evict, same pixels → same
/// frame.
pub struct AtlasPacker {
    pages: Vec<Page>,
    max_pages: usize,
    by_content: HashMap<[u8; 32], AtlasRef>,
    uploads: Vec<PageUpload>,
    warned_full: bool,
}

impl std::fmt::Debug for AtlasPacker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AtlasPacker")
            .field("pages", &self.pages.len())
            .field("frames", &self.by_content.len())
            .finish_non_exhaustive()
    }
}

impl Default for AtlasPacker {
    fn default() -> Self {
        Self::with_max_pages(DEFAULT_MAX_PAGES)
    }
}

impl AtlasPacker {
    /// A packer with a page cap of `max_pages` (at least one).
    pub fn with_max_pages(max_pages: usize) -> Self {
        Self {
            pages: Vec::new(),
            max_pages: max_pages.max(1),
            by_content: HashMap::new(),
            uploads: Vec::new(),
            warned_full: false,
        }
    }

    /// Pages opened so far (the perf overlay's `p`).
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// Distinct pictures packed (the perf overlay's `f`): flat when the same art arrives again.
    pub fn frame_count(&self) -> usize {
        self.by_content.len()
    }

    /// The page cap.
    pub fn max_pages(&self) -> usize {
        self.max_pages
    }

    /// Packs a whole image (a rasterised label, a generated helmet). The same pixels twice give
    /// the same frame.
    pub fn pack(&mut self, img: &RgbaImage) -> Option<AtlasRef> {
        self.pack_frame(FrameSource::cell(img, (0, 0, img.width, img.height)))
    }

    /// Packs a rectangle of an image (`atlasFromImage`). `None` when the rect is empty, outside
    /// the image, larger than a page, or every page is full.
    pub fn pack_frame(&mut self, src: FrameSource<'_>) -> Option<AtlasRef> {
        let (sx, sy, w, h) = src.rect;
        if w == 0 || h == 0 {
            return None;
        }
        if u64::from(sx) + u64::from(w) > u64::from(src.image.width)
            || u64::from(sy) + u64::from(h) > u64::from(src.image.height)
        {
            return None;
        }
        let (bw, bh) = (w + 2 * GUTTER, h + 2 * GUTTER);
        if bw > PAGE_SIZE || bh > PAGE_SIZE {
            return None;
        }
        let block = build_block(&src);
        let mut hasher = Sha256::new();
        hasher.update(w.to_le_bytes());
        hasher.update(h.to_le_bytes());
        hasher.update(&block);
        let key: [u8; 32] = hasher.finalize().into();
        if let Some(hit) = self.by_content.get(&key) {
            return Some(*hit);
        }
        let (page, x, y) = self.reserve(bw, bh)?;
        let at = AtlasRef {
            page: page as u32,
            x: x + GUTTER,
            y: y + GUTTER,
            w,
            h,
        };
        self.uploads.push(PageUpload {
            page: page as u32,
            rect: AtlasRef {
                page: page as u32,
                x,
                y,
                w: bw,
                h: bh,
            },
            rgba: block,
        });
        self.by_content.insert(key, at);
        Some(at)
    }

    /// Uploads produced since the last call, in packing order. The rect of an upload is the
    /// padded block (frame plus gutter); the frame itself is the [`AtlasRef`] the pack returned.
    /// A page index not seen before means "allocate a page".
    pub fn take_uploads(&mut self) -> Vec<PageUpload> {
        std::mem::take(&mut self.uploads)
    }

    /// Reserves `w`×`h` on some page, opening a new one if nothing fits.
    fn reserve(&mut self, w: u32, h: u32) -> Option<(usize, u32, u32)> {
        let want = size2(w as i32, h as i32);
        for (i, p) in self.pages.iter_mut().enumerate() {
            if let Some(a) = p.alloc.allocate(want) {
                return Some((i, a.rectangle.min.x as u32, a.rectangle.min.y as u32));
            }
        }
        if self.pages.len() >= self.max_pages {
            if !self.warned_full {
                self.warned_full = true;
                tracing::warn!(
                    target: "pa_assets",
                    "the atlas is full ({} pages of {PAGE_SIZE}²): further sprites are not drawn. \
                     Expected only if something generates sprites in a loop",
                    self.max_pages
                );
            }
            return None;
        }
        let mut alloc = AtlasAllocator::new(size2(PAGE_SIZE as i32, PAGE_SIZE as i32));
        let a = alloc.allocate(want)?;
        self.pages.push(Page { alloc });
        Some((
            self.pages.len() - 1,
            a.rectangle.min.x as u32,
            a.rectangle.min.y as u32,
        ))
    }
}

/// The padded block of a frame: `(w+2)×(h+2)` straight RGBA, the frame in the middle.
fn build_block(src: &FrameSource<'_>) -> Vec<u8> {
    let (sx, sy, w, h) = src.rect;
    let (w, h) = (w as usize, h as usize);
    let g = GUTTER as usize;
    let bw = w + 2 * g;
    let mut out = vec![0u8; bw * (h + 2 * g) * 4];
    let img = src.image;
    let iw = img.width as usize;
    let px = |x: usize, y: usize| -> [u8; 4] {
        let i = (y * iw + x) * 4;
        [
            img.pixels[i],
            img.pixels[i + 1],
            img.pixels[i + 2],
            img.pixels[i + 3],
        ]
    };
    let shift = src.shift_y as usize;
    for y in 0..h {
        if y < shift {
            continue; // the rows the shift opened at the top stay transparent
        }
        let sy_row = sy as usize + (y - shift);
        for x in 0..w {
            let sx_col = if src.mirror { w - 1 - x } else { x };
            let p = px(sx as usize + sx_col, sy_row);
            let o = ((y + g) * bw + (x + g)) * 4;
            out[o..o + 4].copy_from_slice(&p);
        }
    }
    if src.border == Border::FromSource && !src.mirror && src.shift_y == 0 {
        let (ih, iwi) = (img.height as i64, img.width as i64);
        for by in 0..h + 2 * g {
            for bx in 0..bw {
                let inside = (g..g + h).contains(&by) && (g..g + w).contains(&bx);
                if inside {
                    continue;
                }
                let (ox, oy) = (
                    i64::from(sx) + bx as i64 - g as i64,
                    i64::from(sy) + by as i64 - g as i64,
                );
                if ox >= 0 && oy >= 0 && ox < iwi && oy < ih {
                    let p = px(ox as usize, oy as usize);
                    let o = (by * bw + bx) * 4;
                    out[o..o + 4].copy_from_slice(&p);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> RgbaImage {
        let mut i = RgbaImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let o = ((y * w + x) * 4) as usize;
                i.pixels[o..o + 4].copy_from_slice(&f(x, y));
            }
        }
        i
    }

    #[test]
    fn same_pixels_same_frame_and_one_upload() {
        let a = img(16, 16, |x, y| [x as u8, y as u8, 7, 255]);
        let b = a.clone();
        let mut p = AtlasPacker::default();
        let fa = p.pack(&a).unwrap();
        let fb = p.pack(&b).unwrap();
        assert_eq!(fa, fb);
        assert_eq!(p.frame_count(), 1);
        assert_eq!(p.take_uploads().len(), 1);
        assert!(p.take_uploads().is_empty());
    }

    #[test]
    fn different_pixels_different_frames_with_a_gutter_between() {
        let a = img(16, 16, |_, _| [1, 2, 3, 255]);
        let b = img(16, 16, |_, _| [4, 5, 6, 255]);
        let mut p = AtlasPacker::default();
        let (fa, fb) = (p.pack(&a).unwrap(), p.pack(&b).unwrap());
        assert_ne!(fa, fb);
        if fa.page == fb.page {
            let apart_x = fa.x.abs_diff(fb.x) >= 16 + 2 * GUTTER || fa.x == fb.x;
            let apart_y = fa.y.abs_diff(fb.y) >= 16 + 2 * GUTTER || fa.y == fb.y;
            assert!(apart_x || apart_y, "{fa:?} {fb:?}");
            let overlap = fa.x < fb.x + 16 + GUTTER
                && fb.x < fa.x + 16 + GUTTER
                && fa.y < fb.y + 16 + GUTTER
                && fb.y < fa.y + 16 + GUTTER;
            assert!(!overlap, "frames overlap or touch: {fa:?} {fb:?}");
        }
    }

    #[test]
    fn the_gutter_is_written_transparent_and_the_frame_exactly() {
        let a = img(4, 3, |x, y| [10 + x as u8, 20 + y as u8, 30, 255]);
        let mut p = AtlasPacker::default();
        let f = p.pack(&a).unwrap();
        let up = p.take_uploads();
        assert_eq!(up.len(), 1);
        let u = &up[0];
        assert_eq!((u.rect.x + GUTTER, u.rect.y + GUTTER), (f.x, f.y));
        assert_eq!((u.rect.w, u.rect.h), (6, 5));
        for by in 0..5usize {
            for bx in 0..6usize {
                let o = (by * 6 + bx) * 4;
                let px = &u.rgba[o..o + 4];
                if (1..=3).contains(&by) && (1..=4).contains(&bx) {
                    assert_eq!(px, &a.get(bx as u32 - 1, by as u32 - 1));
                } else {
                    assert_eq!(px, &[0, 0, 0, 0], "gutter at {bx},{by}");
                }
            }
        }
    }

    #[test]
    fn a_border_taken_from_the_source_copies_the_neighbours() {
        let sheet = img(8, 8, |x, y| [x as u8 * 10, y as u8 * 10, 1, 255]);
        let mut p = AtlasPacker::default();
        let f = p
            .pack_frame(FrameSource {
                border: Border::FromSource,
                ..FrameSource::cell(&sheet, (0, 2, 4, 4))
            })
            .unwrap();
        let u = &p.take_uploads()[0];
        // top-left of the block is the source pixel (-1, 1): outside, so transparent
        assert_eq!(&u.rgba[0..4], &[0, 0, 0, 0]);
        // block (1, 0) is source (0, 1)
        assert_eq!(&u.rgba[4..8], &sheet.get(0, 1));
        // right border at block row 1: source (4, 2)
        let o = (6 + 5) * 4;
        assert_eq!(&u.rgba[o..o + 4], &sheet.get(4, 2));
        assert_eq!((f.w, f.h), (4, 4));
    }

    #[test]
    fn mirror_and_shift_are_applied_inside_the_box_and_clipped() {
        let a = img(4, 4, |x, y| [x as u8 + 1, y as u8 + 1, 0, 255]);
        let mut p = AtlasPacker::default();
        p.pack_frame(FrameSource {
            mirror: true,
            shift_y: 1,
            ..FrameSource::cell(&a, (0, 0, 4, 4))
        })
        .unwrap();
        let u = &p.take_uploads()[0];
        let at = |x: usize, y: usize| {
            let o = ((y + 1) * 6 + (x + 1)) * 4;
            [u.rgba[o], u.rgba[o + 1], u.rgba[o + 2], u.rgba[o + 3]]
        };
        for x in 0..4 {
            assert_eq!(at(x, 0), [0, 0, 0, 0], "the opened row is transparent");
        }
        for y in 1..4usize {
            for x in 0..4usize {
                assert_eq!(at(x, y), a.get(3 - x as u32, y as u32 - 1));
            }
        }
    }

    #[test]
    fn pages_are_bounded_and_nothing_is_evicted() {
        let mut p = AtlasPacker::with_max_pages(2);
        let mut refs = Vec::new();
        let mut n = 0u32;
        // 62x62 blocks of 64: 16*16 = 256 per page
        let first = loop {
            let a = img(62, 62, |x, y| {
                [(n & 255) as u8, (n >> 8) as u8, x as u8 ^ y as u8, 255]
            });
            n += 1;
            match p.pack(&a) {
                Some(r) => refs.push(r),
                None => break n,
            }
        };
        assert!(first > 256, "two pages hold more than one");
        assert_eq!(p.page_count(), 2);
        // every earlier frame is still where it was and distinct
        let mut seen = std::collections::HashSet::new();
        for r in &refs {
            assert!(seen.insert(*r), "{r:?} handed out twice");
        }
        // the same pixels still resolve although the pages are full
        let again = img(62, 62, |x, y| [0, 0, x as u8 ^ y as u8, 255]);
        assert_eq!(p.pack(&again), Some(refs[0]));
    }

    #[test]
    fn refuses_empty_oversized_and_out_of_bounds_frames() {
        let a = img(4, 4, |_, _| [1, 1, 1, 255]);
        let mut p = AtlasPacker::default();
        assert!(p.pack_frame(FrameSource::cell(&a, (0, 0, 0, 4))).is_none());
        assert!(p.pack_frame(FrameSource::cell(&a, (2, 2, 4, 4))).is_none());
        let big = RgbaImage::new(PAGE_SIZE - 1, 4);
        assert!(
            p.pack(&big).is_none(),
            "frame plus gutter does not fit a page"
        );
        assert!(p.pack(&RgbaImage::new(PAGE_SIZE - 2, 4)).is_some());
    }
}
