//! CPU glyph-atlas pages: shelf packing with etagere, dirty rectangles for the GPU upload.
//!
//! Pixels are **premultiplied** RGBA8, which is what egui textures are: a mask glyph is stored as
//! `(a, a, a, a)` and tinted by the vertex colour, a colour glyph (emoji) as its own premultiplied
//! colour. Every glyph keeps a one-pixel transparent border so bilinear sampling never bleeds a
//! neighbour in.
//!
//! The atlas is bounded: [`MAX_PAGES`] pages of [`PAGE_SIZE`]². When none has room it is cleared
//! and its [generation](GlyphAtlas::generation) advances, which makes every quad handed out before
//! stale (see `Layout::is_stale`).

use etagere::{AtlasAllocator, size2};

/// Page edge in pixels.
pub const PAGE_SIZE: u32 = 1024;
/// Page count cap: 4 pages of 1024² RGBA8 is 16 MB.
pub const MAX_PAGES: usize = 4;
/// Transparent border around every glyph.
const BORDER: u32 = 1;

/// A changed rect of a glyph atlas page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirtyRect {
    /// Page.
    pub page: u32,
    /// x, y, w, h.
    pub rect: [u32; 4],
    /// Premultiplied RGBA8 bytes of that rect, row by row, `w * h * 4` of them.
    pub rgba: Vec<u8>,
}

struct Page {
    alloc: AtlasAllocator,
    pixels: Vec<u8>,
    /// Union of what changed since the last `take_dirty`: x0, y0, x1, y1.
    dirty: Option<[u32; 4]>,
}

impl Page {
    fn new() -> Page {
        Page {
            alloc: AtlasAllocator::new(size2(PAGE_SIZE as i32, PAGE_SIZE as i32)),
            pixels: vec![0; (PAGE_SIZE * PAGE_SIZE * 4) as usize],
            dirty: None,
        }
    }
}

/// Where a glyph's pixels are in the atlas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Slot {
    pub page: u32,
    /// Top-left of the glyph proper (the border is outside it).
    pub x: u32,
    pub y: u32,
}

/// CPU glyph atlas pages, bounded.
pub struct GlyphAtlas {
    pages: Vec<Page>,
    /// Page cap; `MAX_PAGES` except in the tests that want a full atlas cheaply.
    max_pages: usize,
    generation: u64,
    /// Set when a clear happened while a caller was mid-way, so it can start over.
    cleared_flag: bool,
}

impl Default for GlyphAtlas {
    fn default() -> Self {
        Self::new()
    }
}

impl GlyphAtlas {
    /// An empty atlas; pages are allocated on first use.
    pub fn new() -> GlyphAtlas {
        GlyphAtlas {
            pages: Vec::new(),
            max_pages: MAX_PAGES,
            generation: 0,
            cleared_flag: false,
        }
    }

    /// Dirty rects since the last call (to upload into an egui/wgpu texture), one per page.
    ///
    /// A page that was never touched is not mentioned: create the texture transparent.
    pub fn take_dirty(&mut self) -> Vec<DirtyRect> {
        let mut out = Vec::new();
        for (i, page) in self.pages.iter_mut().enumerate() {
            let Some([x0, y0, x1, y1]) = page.dirty.take() else {
                continue;
            };
            let (w, h) = (x1 - x0, y1 - y0);
            let mut rgba = Vec::with_capacity((w * h * 4) as usize);
            for row in y0..y1 {
                let a = ((row * PAGE_SIZE + x0) * 4) as usize;
                rgba.extend_from_slice(&page.pixels[a..a + (w * 4) as usize]);
            }
            out.push(DirtyRect {
                page: i as u32,
                rect: [x0, y0, w, h],
                rgba,
            });
        }
        out
    }

    #[cfg(test)]
    pub(crate) fn set_max_pages(&mut self, n: usize) {
        self.max_pages = n;
    }

    /// Page edge px.
    pub fn page_size(&self) -> u32 {
        PAGE_SIZE
    }

    /// Pages allocated so far.
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// The full pixel buffer of a page (premultiplied RGBA8, `page_size()²` pixels).
    pub fn page_pixels(&self, page: u32) -> Option<&[u8]> {
        self.pages.get(page as usize).map(|p| p.pixels.as_slice())
    }

    /// Advances every time the atlas is cleared to make room. A quad is valid for the generation it
    /// was produced in.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Bytes held by the page buffers.
    pub fn bytes(&self) -> usize {
        self.pages.len() * (PAGE_SIZE * PAGE_SIZE * 4) as usize
    }

    /// True once if the atlas was cleared since the last call; lets a multi-glyph caller restart.
    pub(crate) fn take_cleared(&mut self) -> bool {
        std::mem::take(&mut self.cleared_flag)
    }

    /// Clears every page now (a generation passes; quads made before are stale).
    pub(crate) fn reset(&mut self) {
        self.clear();
    }

    fn clear(&mut self) {
        self.generation += 1;
        self.cleared_flag = true;
        for page in &mut self.pages {
            page.alloc = AtlasAllocator::new(size2(PAGE_SIZE as i32, PAGE_SIZE as i32));
            // The buffer is not zeroed: nothing refers to it any more and every allocation writes
            // its whole padded rectangle, so the dirty rects keep the GPU copy equal where it
            // matters. Pending uploads of the old content are dropped with the content.
            page.dirty = None;
        }
    }

    /// Reserves a `w`×`h` glyph (plus border) and writes `rgba` (premultiplied, `w*h*4` bytes).
    /// `None` when the glyph is larger than a page.
    pub(crate) fn insert(&mut self, w: u32, h: u32, rgba: &[u8]) -> Option<Slot> {
        debug_assert_eq!(rgba.len(), (w * h * 4) as usize);
        let (pw, ph) = (w + 2 * BORDER, h + 2 * BORDER);
        if pw > PAGE_SIZE || ph > PAGE_SIZE {
            return None;
        }
        let found = self.try_alloc(pw, ph).or_else(|| {
            if self.pages.len() < self.max_pages {
                self.pages.push(Page::new());
                self.try_alloc(pw, ph)
            } else {
                self.clear();
                self.try_alloc(pw, ph)
            }
        });
        let (page_idx, alloc) = found?;
        let page = &mut self.pages[page_idx];
        let (ox, oy) = (alloc.rectangle.min.x as u32, alloc.rectangle.min.y as u32);
        for row in 0..ph {
            let a = (((oy + row) * PAGE_SIZE + ox) * 4) as usize;
            let line = &mut page.pixels[a..a + (pw * 4) as usize];
            if row < BORDER || row >= BORDER + h {
                line.fill(0);
            } else {
                let src = ((row - BORDER) * w * 4) as usize;
                line[..(BORDER * 4) as usize].fill(0);
                line[(BORDER * 4) as usize..((BORDER + w) * 4) as usize]
                    .copy_from_slice(&rgba[src..src + (w * 4) as usize]);
                line[((BORDER + w) * 4) as usize..].fill(0);
            }
        }
        let r = [ox, oy, ox + pw, oy + ph];
        page.dirty = Some(match page.dirty {
            None => r,
            Some(d) => [
                d[0].min(r[0]),
                d[1].min(r[1]),
                d[2].max(r[2]),
                d[3].max(r[3]),
            ],
        });
        Some(Slot {
            page: page_idx as u32,
            x: ox + BORDER,
            y: oy + BORDER,
        })
    }

    fn try_alloc(&mut self, pw: u32, ph: u32) -> Option<(usize, etagere::Allocation)> {
        for (i, page) in self.pages.iter_mut().enumerate() {
            if let Some(a) = page.alloc.allocate(size2(pw as i32, ph as i32)) {
                return Some((i, a));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glyph(w: u32, h: u32, v: u8) -> Vec<u8> {
        vec![v; (w * h * 4) as usize]
    }

    #[test]
    fn insert_writes_pixels_and_border() {
        let mut a = GlyphAtlas::new();
        let s = a.insert(3, 2, &glyph(3, 2, 200)).unwrap();
        let px = a.page_pixels(s.page).unwrap();
        let at = |x: u32, y: u32| px[((y * PAGE_SIZE + x) * 4) as usize];
        assert_eq!(at(s.x, s.y), 200);
        assert_eq!(at(s.x + 2, s.y + 1), 200);
        assert_eq!(at(s.x - 1, s.y), 0, "left border is transparent");
        assert_eq!(at(s.x, s.y + 2), 0, "bottom border is transparent");
    }

    #[test]
    fn dirty_rect_is_one_per_page_and_taken_once() {
        let mut a = GlyphAtlas::new();
        let s1 = a.insert(4, 4, &glyph(4, 4, 9)).unwrap();
        let s2 = a.insert(4, 4, &glyph(4, 4, 7)).unwrap();
        assert_eq!(s1.page, s2.page);
        let d = a.take_dirty();
        assert_eq!(d.len(), 1);
        let [x, y, w, h] = d[0].rect;
        assert!(x < s1.x && y < s1.y);
        assert_eq!(d[0].rgba.len(), (w * h * 4) as usize);
        assert!(a.take_dirty().is_empty());
    }

    #[test]
    fn full_atlas_clears_and_bumps_generation() {
        let mut a = GlyphAtlas::new();
        let g = glyph(1000, 1000, 1);
        for _ in 0..MAX_PAGES {
            assert!(a.insert(1000, 1000, &g).is_some());
        }
        assert_eq!(a.generation(), 0);
        assert_eq!(a.page_count(), MAX_PAGES);
        assert!(a.insert(1000, 1000, &g).is_some());
        assert_eq!(a.generation(), 1);
        assert!(a.take_cleared());
        assert!(!a.take_cleared());
        assert_eq!(a.page_count(), MAX_PAGES, "bounded: no page beyond the cap");
    }

    #[test]
    fn oversized_glyph_is_refused() {
        let mut a = GlyphAtlas::new();
        assert!(a.insert(PAGE_SIZE, 4, &glyph(PAGE_SIZE, 4, 1)).is_none());
    }
}
