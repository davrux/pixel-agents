//! The bridge between pa-text and egui: one [`TextSystem`] per egui context, its glyph atlas pages
//! mirrored as egui textures, and a bounded cache of layouts.
//!
//! Everything a user or a server wrote, and every label of a house widget, is shaped by pa-text
//! (bidi, fallback, colour emoji) and painted as a mesh of atlas quads. egui's own text layout is
//! used only inside `TextEdit` (DEV-09).

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, MutexGuard};

use egui::epaint::{ImageDelta, Mesh, TextureManager, Vertex, WHITE_UV};
use egui::{Color32, ColorImage, Context, Id, Painter, Pos2, Rect, TextureId, TextureOptions};
use pa_text::{
    Align, DecorationKind, FontSet, Layout, PAGE_SIZE, RichText, SpanStyle, TextParams, TextSystem,
};

/// Layouts kept between frames; reaching it drops everything not used in the last two frames.
const CACHE_LIMIT: usize = 768;

/// What a layout depends on.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    text: u64,
    size: u32,
    line_height: u32,
    color: [u8; 4],
    width: u32,
    align: u8,
    scale: u32,
}

fn hash_rich(t: &RichText) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for s in &t.spans {
        s.text.hash(&mut h);
        let SpanStyle {
            bold,
            italic,
            code,
            strike,
            color,
            link,
            mention,
        } = &s.style;
        (bold, italic, code, strike, color, link, mention).hash(&mut h);
        0xffu8.hash(&mut h);
    }
    h.finish()
}

struct Cached {
    layout: Arc<Layout>,
    last_used: u64,
}

/// The state behind [`TextHost`].
pub struct HostInner {
    sys: TextSystem,
    pages: Vec<Option<TextureId>>,
    cache: HashMap<Key, Cached>,
    frame: u64,
    last_pass: u64,
}

/// A shared handle to the context's text system (cheap to clone).
#[derive(Clone)]
pub struct TextHost(Arc<Mutex<HostInner>>);

impl TextHost {
    /// Wraps a system.
    pub fn new(sys: TextSystem) -> TextHost {
        TextHost(Arc::new(Mutex::new(HostInner {
            sys,
            pages: Vec::new(),
            cache: HashMap::new(),
            frame: 0,
            last_pass: u64::MAX,
        })))
    }

    /// The host installed on `ctx`; a bundled-only one (FS Pixel Sans) is made when none is.
    pub fn of(ctx: &Context) -> TextHost {
        let id = Id::unique("pa-kit/text-host");
        if let Some(h) = ctx.data(|d| d.get_temp::<TextHost>(id)) {
            return h;
        }
        let h = TextHost::new(default_system());
        ctx.data_mut(|d| d.insert_temp(id, h.clone()));
        h
    }

    /// Installs `sys` (the app's font set, with the emoji font and system fallback it chose).
    pub fn install(ctx: &Context, sys: TextSystem) -> TextHost {
        let h = TextHost::new(sys);
        ctx.data_mut(|d| d.insert_temp(Id::unique("pa-kit/text-host"), h.clone()));
        h
    }

    fn lock(&self) -> MutexGuard<'_, HostInner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Runs `f` with the raw text system (for callers that need the atlas or label rasteriser).
    pub fn with_system<R>(&self, f: impl FnOnce(&mut TextSystem) -> R) -> R {
        f(&mut self.lock().sys)
    }

    /// Lays out `text` for this context's pixel ratio. `max_width` wraps; `color` is the default.
    #[allow(clippy::too_many_arguments)]
    pub fn layout(
        &self,
        ctx: &Context,
        text: &RichText,
        size: f32,
        line_height: f32,
        color: Color32,
        max_width: Option<f32>,
        align: Align,
    ) -> Arc<Layout> {
        let scale = ctx.pixels_per_point();
        let pass = ctx.cumulative_pass_nr();
        let rgba = color.to_srgba_unmultiplied();
        let key = Key {
            text: hash_rich(text),
            size: size.to_bits(),
            line_height: line_height.to_bits(),
            color: rgba,
            width: max_width.map_or(u32::MAX, f32::to_bits),
            align: align as u8,
            scale: scale.to_bits(),
        };
        let mut g = self.lock();
        let g = &mut *g;
        if g.last_pass != pass {
            g.last_pass = pass;
            g.frame += 1;
        }
        let frame = g.frame;
        if let Some(c) = g.cache.get_mut(&key)
            && !g.sys.is_stale(&c.layout)
        {
            c.last_used = frame;
            return c.layout.clone();
        }
        if g.cache.len() >= CACHE_LIMIT {
            g.cache.retain(|_, c| c.last_used + 2 >= frame);
            if g.cache.len() >= CACHE_LIMIT {
                g.cache.clear();
            }
        }
        let layout = Arc::new(g.sys.layout_scaled(
            text,
            TextParams {
                size,
                line_height,
                color: rgba,
            },
            max_width,
            align,
            scale,
        ));
        g.cache.insert(
            key,
            Cached {
                layout: layout.clone(),
                last_used: frame,
            },
        );
        sync_pages(&mut g.sys, &mut g.pages, ctx);
        layout
    }

    /// Paints a layout with its top-left at `origin` (snapped to a physical pixel).
    pub fn paint(&self, painter: &Painter, origin: Pos2, layout: &Layout, tint: Option<Color32>) {
        let ctx = painter.ctx();
        let ppp = ctx.pixels_per_point();
        let origin = Pos2::new(
            (origin.x * ppp).round() / ppp,
            (origin.y * ppp).round() / ppp,
        );
        for d in layout
            .decorations()
            .iter()
            .filter(|d| d.kind == DecorationKind::Background)
        {
            painter.rect_filled(shift(d.rect, origin), 0.0, rgba(d.color));
        }
        let g = self.lock();
        let mut meshes: Vec<(u32, Mesh)> = Vec::new();
        for q in layout.quads() {
            let Some(Some(tex)) = g.pages.get(q.page as usize).copied() else {
                continue;
            };
            let m = match meshes.iter_mut().find(|(p, _)| *p == q.page) {
                Some((_, m)) => m,
                None => {
                    meshes.push((q.page, Mesh::with_texture(tex)));
                    &mut meshes.last_mut().expect("just pushed").1
                }
            };
            let color = if q.is_color {
                Color32::WHITE
            } else {
                tint.unwrap_or_else(|| rgba(q.color))
            };
            let r = shift(q.pos, origin);
            let s = PAGE_SIZE as f32;
            let uv = Rect::from_min_max(
                Pos2::new(q.uv[0] / s, q.uv[1] / s),
                Pos2::new(q.uv[2] / s, q.uv[3] / s),
            );
            let i = m.vertices.len() as u32;
            for (p, u) in [
                (r.left_top(), uv.left_top()),
                (r.right_top(), uv.right_top()),
                (r.right_bottom(), uv.right_bottom()),
                (r.left_bottom(), uv.left_bottom()),
            ] {
                m.vertices.push(Vertex {
                    pos: p,
                    uv: u,
                    color,
                });
            }
            m.indices
                .extend_from_slice(&[i, i + 1, i + 2, i, i + 2, i + 3]);
        }
        drop(g);
        for (_, m) in meshes {
            painter.add(egui::Shape::mesh(m));
        }
        let _ = WHITE_UV;
        for d in layout
            .decorations()
            .iter()
            .filter(|d| d.kind != DecorationKind::Background)
        {
            painter.rect_filled(
                shift(d.rect, origin),
                0.0,
                tint.unwrap_or_else(|| rgba(d.color)),
            );
        }
    }

    /// Live egui texture pages (tests assert they stay bounded).
    pub fn page_count(&self) -> usize {
        self.lock().pages.iter().flatten().count()
    }
}

fn shift(r: [f32; 4], o: Pos2) -> Rect {
    Rect::from_min_max(
        Pos2::new(o.x + r[0], o.y + r[1]),
        Pos2::new(o.x + r[2], o.y + r[3]),
    )
}

fn rgba(c: [u8; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])
}

/// Mirrors the atlas' dirty rects into egui textures.
fn sync_pages(sys: &mut TextSystem, pages: &mut Vec<Option<TextureId>>, ctx: &Context) {
    let dirty = sys.atlas().take_dirty();
    if dirty.is_empty() {
        return;
    }
    let tm = ctx.tex_manager();
    let mut tm = tm.write();
    for d in dirty {
        let i = d.page as usize;
        if pages.len() <= i {
            pages.resize(i + 1, None);
        }
        let opts = TextureOptions::LINEAR;
        let id = match pages[i] {
            Some(id) => id,
            None => {
                let blank = ColorImage::filled(
                    [PAGE_SIZE as usize, PAGE_SIZE as usize],
                    Color32::TRANSPARENT,
                );
                let id = alloc(&mut tm, format!("pa-kit/glyphs/{i}"), blank, opts);
                pages[i] = Some(id);
                id
            }
        };
        let [x, y, w, h] = d.rect;
        let img = ColorImage::from_rgba_premultiplied([w as usize, h as usize], &d.rgba);
        tm.set(id, ImageDelta::partial([x as usize, y as usize], img, opts));
    }
}

fn alloc(tm: &mut TextureManager, name: String, img: ColorImage, o: TextureOptions) -> TextureId {
    tm.alloc(name, img.into(), o)
}

/// The text system a context gets when the app installs none: FS Pixel Sans only.
pub fn default_system() -> TextSystem {
    TextSystem::new(FontSet::bundled_only([Arc::from(
        crate::FS_PIXEL_SANS.to_vec().into_boxed_slice(),
    )]))
}
