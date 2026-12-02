//! The text stack for every string that came from a user or a server (wave 1): parley layout with
//! bidi and shaping, fontique fallback (bundled fonts first, system fonts only for scripts they
//! lack; libfontconfig is opened at run time, so a host without it still starts), swash raster
//! into CPU glyph-atlas pages, rich spans, the dir=auto rule, hit testing, selection across
//! blocks, links, and a one-shot label rasteriser for world text (map labels in the four
//! [`LabelFamily`] choices, head markers). GPU-free; pa-kit paints its output as egui meshes, pa-drawlist uploads labels
//! into the world atlas.
//!
//! # Conventions
//!
//! * Geometry is in **logical pixels**, origin at the layout's top-left, rects are
//!   `[x0, y0, x1, y1]`. [`TextSystem::layout_scaled`] shapes and rasters at `scale` physical
//!   pixels per logical pixel and divides back.
//! * Byte offsets index the logical text ([`Layout::text`]), always on char boundaries.
//! * Atlas pixels are premultiplied RGBA8 ([`GlyphAtlas`]). A quad is valid for the atlas
//!   generation it was made in; [`TextSystem::is_stale`] / [`TextSystem::refresh`] handle the
//!   (rare) clear.
//! * Tests construct the system with `system_fallback: false`, so output is the same everywhere.

mod atlas;
mod direction;
mod fonts;
mod label;
mod layout;
mod raster;
mod selection;
mod system;

pub use atlas::{DirtyRect, GlyphAtlas, MAX_PAGES, PAGE_SIZE};
pub use direction::{Direction, base_direction};
pub use fonts::{FontSet, LabelFamily};
pub use label::{
    LabelImage, LabelStyle, MARKER_COLOR, MarkerStyle, rasterize_label, rasterize_marker,
};
pub use layout::{
    Align, CODE_BACKGROUND, Cursor, Decoration, DecorationKind, GlyphQuad, LINK_COLOR, Layout,
    LinkArea, MENTION_BACKGROUND, RichText, Span, SpanStyle, TextParams,
};
pub use selection::BlockSelection;
pub use system::TextSystem;
