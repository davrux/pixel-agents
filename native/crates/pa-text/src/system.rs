//! The text system: font collection, layout context, rasteriser and glyph atlas.

use std::collections::HashMap;
use std::ops::Range;

use parley::layout::{Alignment, AlignmentOptions, PositionedLayoutItem};
use parley::{
    CHROMIUM_LINE_BREAK_OVERRIDE, FontStyle, FontWeight, LayoutContext, LineHeight, StyleProperty,
};

use crate::atlas::{GlyphAtlas, Slot};
use crate::direction::{Direction, base_direction};
use crate::fonts::{Families, FontSet, LabelFamily, build_context};
use crate::layout::{
    Align, CODE_BACKGROUND, Decoration, DecorationKind, GlyphQuad, LINK_COLOR, Layout, LinkArea,
    MENTION_BACKGROUND, Placed, RichText, TextParams,
};
use crate::raster::{FontInstance, InstanceKey, Paint, Rasterizer, mask_to_rgba};

/// A glyph already in the atlas.
#[derive(Clone, Copy)]
struct Cached {
    slot: Slot,
    left: i32,
    top: i32,
    width: u32,
    height: u32,
    is_color: bool,
}

/// Bound on the glyph cache. It is dropped whenever the atlas is cleared, and reaching it clears
/// the atlas.
const MAX_CACHED_GLYPHS: usize = 20_000;

/// Font collection, layout context and glyph atlas.
pub struct TextSystem {
    pub(crate) fcx: parley::FontContext,
    lcx: LayoutContext<u32>,
    pub(crate) families: Families,
    pub(crate) raster: Rasterizer,
    atlas: GlyphAtlas,
    cache: HashMap<(InstanceKey, u32), Option<Cached>>,
    cache_generation: u64,
    max_cached: usize,
}

impl TextSystem {
    /// Creates the system; never fails for lack of fontconfig (logs once, bundled only).
    pub fn new(fonts: FontSet) -> TextSystem {
        let (fcx, families) = build_context(&fonts);
        if families.text.is_empty() && !fonts.system_fallback {
            tracing::warn!("pa-text: no bundled text font; layouts will be empty of glyphs");
        }
        TextSystem {
            fcx,
            lcx: LayoutContext::new(),
            families,
            raster: Rasterizer::default(),
            atlas: GlyphAtlas::new(),
            cache: HashMap::new(),
            cache_generation: 0,
            max_cached: MAX_CACHED_GLYPHS,
        }
    }

    /// True when system fonts were allowed and the host has any. False without fontconfig (or with
    /// an empty font directory): the text then runs on the bundled fonts alone.
    pub fn has_system_fonts(&self) -> bool {
        self.families.system_found
    }

    /// The glyph atlas.
    pub fn atlas(&mut self) -> &mut GlyphAtlas {
        &mut self.atlas
    }

    /// Lays out a paragraph with first-strong direction at scale 1.
    pub fn layout(
        &mut self,
        text: &RichText,
        params: TextParams,
        max_width: Option<f32>,
        align: Align,
    ) -> Layout {
        self.layout_scaled(text, params, max_width, align, 1.0)
    }

    /// Lays out a paragraph for a display with `scale` physical pixels per logical pixel (egui's
    /// `pixels_per_point`). Shaping and rasterisation happen at the physical size; the returned
    /// geometry is in logical pixels.
    pub fn layout_scaled(
        &mut self,
        text: &RichText,
        params: TextParams,
        max_width: Option<f32>,
        align: Align,
        scale: f32,
    ) -> Layout {
        let mut l =
            self.layout_text_only(text, params, max_width, align, scale, LabelFamily::Pixel);
        self.build_quads(&mut l);
        l
    }

    /// True when the atlas has been cleared since `layout` got its quads.
    pub fn is_stale(&self, layout: &Layout) -> bool {
        layout.is_stale(self.atlas.generation())
    }

    /// Re-rasterises a stale layout's glyphs into the current atlas (cheap: shaping is kept).
    pub fn refresh(&mut self, layout: &mut Layout) {
        if self.is_stale(layout) {
            self.build_quads(layout);
        }
    }

    /// Everything but the atlas: shaping, line breaking, decorations, links. Used by
    /// `rasterize_label`, which draws the glyphs itself.
    pub(crate) fn layout_text_only(
        &mut self,
        text: &RichText,
        params: TextParams,
        max_width: Option<f32>,
        align: Align,
        scale: f32,
        family: LabelFamily,
    ) -> Layout {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        let size = if params.size.is_finite() && params.size > 0.0 {
            params.size
        } else {
            14.0
        };
        let s: String = text.text();
        let dir = base_direction(&s);

        // Byte ranges of the spans.
        let mut spans = Vec::with_capacity(text.spans.len());
        let mut at = 0usize;
        for sp in &text.spans {
            spans.push((at..at + sp.text.len(), sp.style.clone()));
            at += sp.text.len();
        }

        let plain = self.families.label_stack(family);
        let code = self.families.stack(true);
        let mut b = self.lcx.ranged_builder(&mut self.fcx, &s, scale, true);
        b.push_default(StyleProperty::FontSize(size));
        b.push_default(StyleProperty::FontFamily(plain));
        b.push_default(StyleProperty::LineHeight(if params.line_height > 0.0 {
            LineHeight::Absolute(params.line_height)
        } else {
            LineHeight::NORMAL
        }));
        b.set_base_direction(match dir {
            Direction::Ltr => parley::BaseDirection::Ltr,
            Direction::Rtl => parley::BaseDirection::Rtl,
        });
        b.set_line_break_override(Some(CHROMIUM_LINE_BREAK_OVERRIDE));
        for (i, (r, st)) in spans.iter().enumerate() {
            if r.is_empty() {
                continue;
            }
            b.push(StyleProperty::Brush(i as u32), r.clone());
            if st.code {
                b.push(StyleProperty::FontFamily(code.clone()), r.clone());
            }
            if st.bold {
                b.push(StyleProperty::FontWeight(FontWeight::BOLD), r.clone());
            }
            if st.italic {
                b.push(StyleProperty::FontStyle(FontStyle::Italic), r.clone());
            }
            if st.strike {
                b.push(StyleProperty::Strikethrough(true), r.clone());
            }
            if st.link.is_some() {
                b.push(StyleProperty::Underline(true), r.clone());
            }
        }
        let mut inner = b.build(&s);
        inner.set_alignment(
            match align {
                Align::Start => Alignment::Start,
                Align::Center => Alignment::Center,
                Align::End => Alignment::End,
            },
            AlignmentOptions {
                align_when_overflowing: false,
                ..AlignmentOptions::default()
            },
        );
        // Alignment is read when lines are broken, so it is set first.
        inner.break_all_lines(max_width.map(|w| (w * scale).max(1.0)));

        let size_px = (inner.width() / scale, inner.height() / scale);
        let mut layout = Layout {
            text: s,
            inner,
            scale,
            dir,
            spans,
            instances: Vec::new(),
            placed: Vec::new(),
            quads: Vec::new(),
            decorations: Vec::new(),
            links: Vec::new(),
            mentions: Vec::new(),
            size: size_px,
            generation: self.atlas.generation(),
        };
        collect_glyphs(&mut layout, params.color);
        collect_areas(&mut layout);
        layout
    }

    /// Puts every glyph of the layout into the atlas and builds the quads. If the atlas has to be
    /// cleared half way, the layout starts over on the emptied atlas so its own quads are never a
    /// mix of generations. A layout that needs more than the whole atlas clears it again on the
    /// second pass; its quads from before that clear point at slots later glyphs overwrote, so
    /// they are dropped (the glyphs missing from the end of such a layout beat wrong ones).
    fn build_quads(&mut self, layout: &mut Layout) {
        for attempt in 0..2 {
            self.atlas.take_cleared();
            let quads = self.quads_for(layout);
            let cleared = self.atlas.take_cleared();
            if !cleared || attempt == 1 {
                let current = self.atlas.generation();
                if cleared {
                    tracing::warn!(
                        "pa-text: a layout does not fit the glyph atlas; its first glyphs are not drawn"
                    );
                }
                layout.quads = quads
                    .into_iter()
                    .filter(|(generation, _)| *generation == current)
                    .map(|(_, q)| q)
                    .collect();
                layout.generation = current;
                return;
            }
        }
    }

    /// The quads of a layout, each with the atlas generation its slot belongs to.
    fn quads_for(&mut self, layout: &Layout) -> Vec<(u64, GlyphQuad)> {
        let scale = layout.scale;
        let mut out = Vec::with_capacity(layout.placed.len());
        for p in &layout.placed {
            let inst = &layout.instances[p.instance as usize];
            let Some(c) = self.cached_glyph(inst, p.glyph) else {
                continue;
            };
            // Whole physical pixels, so text stays crisp and a pixel font stays a pixel font.
            let ox = p.x.round() + c.left as f32;
            let oy = p.y.round() - c.top as f32;
            let (w, h) = (c.width as f32, c.height as f32);
            out.push((
                self.atlas.generation(),
                GlyphQuad {
                    page: c.slot.page,
                    uv: [
                        c.slot.x as f32,
                        c.slot.y as f32,
                        (c.slot.x + c.width) as f32,
                        (c.slot.y + c.height) as f32,
                    ],
                    pos: [ox / scale, oy / scale, (ox + w) / scale, (oy + h) / scale],
                    color: if c.is_color { [255; 4] } else { p.color },
                    is_color: c.is_color,
                },
            ));
        }
        out
    }

    fn cached_glyph(&mut self, inst: &FontInstance, glyph: u32) -> Option<Cached> {
        // The cache and the atlas are bounded together: a cache that forgot a glyph while its
        // pixels stayed in a page would put a second copy of it there, and the duplicates fill the
        // pages early. So a full cache clears the atlas too, and the generation check below
        // empties the cache with it.
        if self.cache.len() >= self.max_cached {
            self.atlas.reset();
        }
        if self.cache_generation != self.atlas.generation() {
            self.cache.clear();
            self.cache_generation = self.atlas.generation();
        }
        let key = (inst.key(), glyph);
        if let Some(c) = self.cache.get(&key) {
            return *c;
        }
        let entry = self
            .raster
            .render(inst, glyph as swash::GlyphId, Paint::Fill)
            .and_then(|bm| {
                let rgba = if bm.is_color {
                    bm.data.clone()
                } else {
                    mask_to_rgba(&bm.data)
                };
                let slot = self.atlas.insert(bm.width, bm.height, &rgba)?;
                Some(Cached {
                    slot,
                    left: bm.left,
                    top: bm.top,
                    width: bm.width,
                    height: bm.height,
                    is_color: bm.is_color,
                })
            });
        // The insert may have cleared the atlas; what is cached from before is then wrong, and
        // this entry belongs to the new generation.
        if self.cache_generation != self.atlas.generation() {
            self.cache.clear();
            self.cache_generation = self.atlas.generation();
        }
        self.cache.insert(key, entry);
        entry
    }
}

/// Walks the parley layout and records every glyph, with its font instance, and the strike and
/// underline decorations.
fn collect_glyphs(layout: &mut Layout, default_color: [u8; 4]) {
    let scale = layout.scale;
    let mut instances: Vec<FontInstance> = Vec::new();
    let mut placed: Vec<Placed> = Vec::new();
    let mut decorations: Vec<Decoration> = Vec::new();
    let span_color = |i: u32, layout: &Layout| -> [u8; 4] {
        match layout.spans.get(i as usize).map(|s| &s.1) {
            Some(st) => st.color.unwrap_or(if st.link.is_some() {
                LINK_COLOR
            } else {
                default_color
            }),
            None => default_color,
        }
    };
    for line in layout.inner.lines() {
        for item in line.items() {
            let PositionedLayoutItem::GlyphRun(gr) = item else {
                continue;
            };
            let run = gr.run();
            let syn = run.synthesis();
            let instance = FontInstance {
                data: run.font().clone(),
                coords: run
                    .normalized_coords()
                    .iter()
                    .map(|c| c.to_bits())
                    .collect(),
                embolden: syn.embolden(),
                skew: syn.skew(),
                size: run.font_size(),
            };
            let idx = match instances.iter().position(|i| i.key() == instance.key()) {
                Some(i) => i,
                None => {
                    instances.push(instance);
                    instances.len() - 1
                }
            };
            let brush = gr.style().brush;
            let color = span_color(brush, layout);
            for g in gr.positioned_glyphs() {
                placed.push(Placed {
                    instance: idx as u32,
                    glyph: g.id,
                    x: g.x,
                    y: g.y,
                    color,
                });
            }
            let m = run.font_metrics();
            let (x0, x1) = (gr.offset(), gr.offset() + gr.advance());
            let mut line_rect = |top: f32, h: f32, kind: DecorationKind| {
                let (top, h) = (top.round(), h.round().max(1.0));
                decorations.push(Decoration {
                    kind,
                    rect: [x0 / scale, top / scale, x1 / scale, (top + h) / scale],
                    color,
                });
            };
            // Where a browser puts an `auto` decoration, which is what the original's links and
            // struck text get. The font's own figures are NOT used, as Chromium does not use them
            // either: FS Pixel Sans declares its underline 204 units ABOVE the baseline, which
            // drew the line through the feet of the letters. Measured in headless Chromium with
            // this font at 10 to 32 px and at 1x and 2x (DEV-TEXT-3):
            //   thickness  max(1, size / 10) CSS px, drawn floored;
            //   underline  max(1, ceil(thickness / 2)) CSS px below the baseline;
            //   strike     centred a third of the ascent above the baseline.
            // All of it in CSS px first, so a 2x display doubles the line instead of re-deriving
            // it from a 32 px font.
            let auto = (run.font_size() / scale / 10.0).max(1.0);
            let thick = auto.floor() * scale;
            let base = gr.baseline().round();
            if let Some(d) = &gr.style().underline {
                let top = match d.offset {
                    Some(o) => gr.baseline() - o,
                    None => base + (auto / 2.0).ceil().max(1.0) * scale,
                };
                line_rect(top, d.size.unwrap_or(thick), DecorationKind::Underline);
            }
            if let Some(d) = &gr.style().strikethrough {
                let top = match d.offset {
                    Some(o) => gr.baseline() - o,
                    // Rounded in CSS px against a whole CSS baseline, like the browser: at 2x a
                    // 24 px strike starts 16 device px above the feet, not the 15 that rounding
                    // in device px gives.
                    None => {
                        let up = m.ascent / scale / 3.0 + auto / 2.0;
                        base + (0.5 - up).floor() * scale
                    }
                };
                line_rect(top, d.size.unwrap_or(thick), DecorationKind::Strike);
            }
        }
    }
    layout.instances = instances;
    layout.placed = placed;
    layout.decorations = decorations;
}

/// Link and mention areas, and the boxes behind code and mentions.
fn collect_areas(layout: &mut Layout) {
    let spans: Vec<(Range<usize>, crate::SpanStyle)> = layout.spans.clone();
    let mut backgrounds = Vec::new();
    for (range, st) in &spans {
        if range.is_empty() {
            continue;
        }
        let rects = layout.selection_rects(range.clone());
        if let Some(target) = &st.link {
            layout.links.push(LinkArea {
                target: target.clone(),
                rects: rects.clone(),
            });
        }
        if let Some(target) = &st.mention {
            layout.mentions.push(LinkArea {
                target: target.clone(),
                rects: rects.clone(),
            });
        }
        let bg = if st.code {
            Some(CODE_BACKGROUND)
        } else if st.mention.is_some() {
            Some(MENTION_BACKGROUND)
        } else {
            None
        };
        if let Some(color) = bg {
            for rect in rects {
                backgrounds.push(Decoration {
                    kind: DecorationKind::Background,
                    rect,
                    color,
                });
            }
        }
    }
    // Backgrounds first: they are painted behind everything else.
    backgrounds.append(&mut layout.decorations);
    layout.decorations = backgrounds;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raster::mask_to_rgba;

    fn system() -> TextSystem {
        let font = |n: &str| -> std::sync::Arc<[u8]> {
            std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fonts/").to_owned() + n)
                .unwrap()
                .into()
        };
        TextSystem::new(FontSet::bundled_only([font(
            "FSPixelSansUnicode-Regular.ttf",
        )]))
    }

    fn params(size: f32) -> TextParams {
        TextParams {
            size,
            line_height: 0.0,
            color: [255; 4],
        }
    }

    /// The pixels the atlas holds under a quad, as `w*h*4` bytes.
    fn atlas_pixels(sys: &mut TextSystem, q: &GlyphQuad) -> Vec<u8> {
        let size = sys.atlas().page_size();
        let page = sys.atlas().page_pixels(q.page).unwrap().to_vec();
        let mut out = Vec::new();
        for y in q.uv[1] as u32..q.uv[3] as u32 {
            let a = ((y * size + q.uv[0] as u32) * 4) as usize;
            out.extend_from_slice(&page[a..a + ((q.uv[2] - q.uv[0]) as usize) * 4]);
        }
        out
    }

    /// Every quad of `layout` shows the glyph it was made for: re-rasterise the glyphs in order and
    /// compare with what the atlas holds. Quads that were dropped are the first ones, so the
    /// survivors line up with the END of the glyph list.
    fn assert_quads_are_their_glyphs(sys: &mut TextSystem, layout: &Layout, what: &str) {
        let mut fresh = Vec::new();
        for p in &layout.placed {
            let inst = &layout.instances[p.instance as usize];
            if let Some(bm) = sys
                .raster
                .render(inst, p.glyph as swash::GlyphId, Paint::Fill)
            {
                let rgba = if bm.is_color {
                    bm.data.clone()
                } else {
                    mask_to_rgba(&bm.data)
                };
                fresh.push((bm.width, bm.height, rgba));
            }
        }
        let quads = layout.quads().to_vec();
        assert!(quads.len() <= fresh.len(), "{what}: more quads than glyphs");
        let tail = &fresh[fresh.len() - quads.len()..];
        for (i, (q, (w, h, rgba))) in quads.iter().zip(tail).enumerate() {
            assert_eq!(
                ((q.uv[2] - q.uv[0]) as u32, (q.uv[3] - q.uv[1]) as u32),
                (*w, *h),
                "{what}: quad {i} size"
            );
            assert_eq!(
                &atlas_pixels(sys, q),
                rgba,
                "{what}: quad {i} shows another glyph"
            );
        }
    }

    #[test]
    fn a_full_glyph_cache_clears_the_atlas_instead_of_duplicating_into_it() {
        let mut sys = system();
        sys.max_cached = 12;
        let first = sys.layout(
            &RichText::plain("aabbccddeeffgg"),
            params(16.0),
            None,
            Align::Start,
        );
        assert_eq!(sys.atlas().generation(), 0);
        // Seven distinct glyphs cached; this layout adds seven more, past the bound.
        let second = sys.layout(
            &RichText::plain("hhiijjkkllmmnn"),
            params(16.0),
            None,
            Align::Start,
        );
        assert_eq!(
            sys.atlas().generation(),
            1,
            "the bound cleared the atlas with the cache"
        );
        assert!(sys.is_stale(&first) && !sys.is_stale(&second));
        // No glyph is in the atlas twice: equal letters share one rectangle.
        let q = second.quads();
        assert_eq!(q.len(), 14);
        for pair in q.chunks(2) {
            assert_eq!(pair[0].uv, pair[1].uv, "a glyph was inserted twice");
        }
        assert_quads_are_their_glyphs(&mut sys, &second, "second");
        let mut first = first;
        sys.refresh(&mut first);
        assert!(!sys.is_stale(&first));
        assert_quads_are_their_glyphs(&mut sys, &first, "refreshed first");
    }

    #[test]
    fn a_layout_larger_than_the_atlas_never_draws_a_wrong_glyph() {
        let mut sys = system();
        sys.atlas().set_max_pages(1);
        // About 500 distinct glyphs at 120 px: several times one 1024-square page.
        let text: String = ('\u{100}'..'\u{300}').collect();
        let l = sys.layout(&RichText::plain(text), params(120.0), None, Align::Start);
        assert!(
            sys.atlas().generation() >= 1,
            "the layout was meant to overflow the atlas"
        );
        assert!(!l.quads().is_empty(), "the glyphs that fit are drawn");
        assert!(
            l.quads().len() < l.placed.len(),
            "the first glyphs are dropped, not corrupted"
        );
        assert_quads_are_their_glyphs(&mut sys, &l, "overflowing layout");
        assert!(!sys.is_stale(&l));
    }
}
