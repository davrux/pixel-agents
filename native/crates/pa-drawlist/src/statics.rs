//! The static world (`PhaserRenderer.buildStatic`, RENDER-16..21, RENDER-55): ground cells,
//! decals, placed images, wall pieces and map text labels.
//!
//! They are built into one list that only changes when the map, the tilesets or an image that
//! landed late changes ([`DrawBuilder::statics_stale`] reads the scene's layout generation and
//! what the art store can resolve, so there is no "remember to invalidate" list whose failure
//! mode is a stale map). pa-render sorts it once,
//! culls it by RENDER-26 and merges it with the dynamic list; here only the creation order is
//! fixed: ground (row-major), decals (paint order), placed images, wall edges then wall faces,
//! text labels, which is the order that breaks depth ties (DEV-23, DEV-RENDER-2).

use std::collections::{HashMap, HashSet};

use pa_assets::{ArtStore, AtlasRef, FrameLookup};
use pa_media::RgbaImage;
use pa_render::{Sampling, Sprite, SpriteFlags, SpriteKind, TexRef};
use pa_shared::consts::TILE_SIZE;
use pa_shared::layout::{
    ERROR_TILE_RGB, FLAT_FILL_RGB, GroundDraw, OfficeLayout, SheetCellRef, cell_orientation,
    decal_instances, ground_draw, orientation_of, wall_instances,
};
use pa_text::{LabelFamily, LabelImage, LabelStyle, TextSystem, rasterize_label};

use crate::geom::{Draw, tint_rgb};
use crate::{DrawBuilder, Frame, OwnedTexture};

/// `FLOOR_DEPTH`.
pub(crate) const FLOOR_DEPTH: f64 = -100_000.0;
/// `IMAGE_DEPTH` (`FLOOR_DEPTH + 1`).
pub(crate) const IMAGE_DEPTH: f64 = FLOOR_DEPTH + 1.0;
const T: f64 = TILE_SIZE as f64;

/// What makes two map labels the same picture.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct LabelKey {
    text: String,
    size_bits: u32,
    color: [u8; 4],
    family: String,
}

/// The rows of ink in `img` (alpha >= `min_alpha`): first and one past the last, or `None` when it is blank.
fn ink_rows(img: &LabelImage, min_alpha: u8) -> Option<(u32, u32)> {
    let w = img.width as usize;
    let mut first = None;
    let mut last = 0;
    for y in 0..img.height as usize {
        if img.pixels[y * w * 4..(y + 1) * w * 4]
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[3] >= min_alpha)
        {
            first.get_or_insert(y as u32);
            last = y as u32 + 1;
        }
    }
    first.map(|f| (f, last))
}

/// Puts a map label's raster into the box Phaser 4.2.1's `Text` gives it.
///
/// pa-text sizes a line from the font's own ascent and descent (Chromium's `fontBoundingBox`); Phaser 4
/// sizes it from the INK of its test string `|MÉqgy` (`actualBoundingBoxAscent` / `Descent`), and the box
/// is `ascent + descent + strokeThickness` tall, the baseline `ascent + 0.5` below its top, and
/// `ceil(advance + strokeThickness)` wide. For the bundled pixel font at 32 px that is 23 rows where the
/// font box gives 34, which moves the ink by four and a half pixels against the anchor (measured:
/// `oracle/capture-geometry.mjs`, `M1` at 32 px is 25x23 in Phaser and was 26x34 here). The label is
/// raster-compared nowhere else, so the box is re-cut here from two probes of the same rasteriser: the
/// baseline from an `M`, the ink extent from the test string.
fn phaser_label_box(
    text: &mut TextSystem,
    img: LabelImage,
    string: &str,
    size: f32,
    family: LabelFamily,
) -> LabelImage {
    // Several lines (a newline in the text) are laid out by pa-text's line box; Phaser's rule above is
    // per line and is applied to one line only.
    if string.contains('\n') || img.width < 2 || img.height < 2 {
        return img;
    }
    let probe = |text: &mut TextSystem, s: &str| {
        rasterize_label(
            text,
            s,
            LabelStyle {
                size,
                color: [255, 255, 255, 255],
                stroke: None,
                max_width: None,
                family,
            },
        )
    };
    let m = probe(text, "M");
    let all = probe(text, "|M\u{c9}qgy");
    // The baseline is where an `M` stops (solid ink); the extent is Chromium's `actualBoundingBox`, which
    // counts any outline coverage, however faint, so it is read at alpha 1.
    let (Some((_, m_bottom)), Some((top, bottom))) = (ink_rows(&m, 128), ink_rows(&all, 1)) else {
        return img;
    };
    let baseline0 = m_bottom as i64;
    let asc = baseline0 - i64::from(top);
    let desc = i64::from(bottom) - baseline0;
    if asc <= 0 || desc < 0 {
        return img;
    }
    // Rows of the source that become row 0: the image carries a one pixel pad above its line box, and the
    // baseline is `asc + 1` rows below the top of Phaser's box (the fill ends on row `asc`).
    let src_top = baseline0 + 1 - (asc + 1);
    let new_h = (asc + desc + 1) as u32;
    let new_w = img.width - 1;
    let mut pixels = vec![0u8; (new_w * new_h * 4) as usize];
    for y in 0..new_h as i64 {
        let sy = y + src_top;
        if sy < 0 || sy >= i64::from(img.height) {
            continue;
        }
        let n = (new_w * 4) as usize;
        let s0 = sy as usize * img.width as usize * 4;
        let d0 = y as usize * n;
        pixels[d0..d0 + n].copy_from_slice(&img.pixels[s0..s0 + n]);
    }
    LabelImage {
        width: new_w,
        height: new_h,
        pixels,
    }
}

/// What the static layer was built from.
#[derive(Debug)]
pub(crate) struct StaticsState {
    /// `SceneView::layout_generation` it was built from (the scene bumps it on every
    /// `layoutLoaded`), and the shape of the map as a cheap second opinion.
    layout_generation: u64,
    layout_shape: (u32, u32, usize),
    layout_present: bool,
    art: ArtKey,
    catalog_len: usize,
    has_host: bool,
    /// The distinct decal ids and what the catalog said about them: a reload that changes one is
    /// noticed without walking every decal each frame.
    decal_probe: Vec<(String, Option<(f64, f64, bool)>)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ArtKey {
    tilesets: usize,
    ref_images: usize,
    placed_images: usize,
    atlas: bool,
    /// Released images whose pixels came back since: what was "on its way" can now be drawn.
    redecoded: u64,
}

fn shape(l: &OfficeLayout) -> (u32, u32, usize) {
    (l.cols, l.rows, l.tiles.len())
}

fn art_key(art: &ArtStore) -> ArtKey {
    let s = art.stats();
    ArtKey {
        tilesets: s.tilesets,
        ref_images: s.ref_images,
        placed_images: s.placed_images,
        atlas: art.has_atlas(),
        redecoded: art.redecodes_landed(),
    }
}

/// What an id resolves to when it is drawn at a spot.
pub(crate) enum Art {
    /// Real art.
    Frame(AtlasRef),
    /// The engine's missing-image placeholder (`__MISSING`, 32x32): an id nothing can resolve.
    Placeholder(AtlasRef),
    /// Nothing yet: art in flight draws nothing (DEV-07).
    Nothing,
}

/// `spriteTextureFor(id)` for the art that arrives as an image.
pub(crate) fn resolve_art(art: &ArtStore, id: &str) -> Art {
    match art.furniture_frame(id) {
        FrameLookup::Ready(f) => Art::Frame(f),
        FrameLookup::Pending => Art::Nothing,
        FrameLookup::Missing => art.missing_frame().map_or(Art::Nothing, Art::Placeholder),
    }
}

impl DrawBuilder {
    /// A 1x1 opaque white frame: every flat fill is this, scaled and tinted.
    pub(crate) fn solid_frame(&mut self, art: &ArtStore) -> Option<AtlasRef> {
        if let Some(s) = self.solid {
            return s;
        }
        let img = RgbaImage {
            width: 1,
            height: 1,
            pixels: vec![255; 4],
        };
        let f = art.pack_image(&img);
        self.solid = Some(f);
        f
    }

    /// Whether the static layer must be rebuilt: the map, what the art store can resolve, or the
    /// catalog differ from what it was built from.
    pub(crate) fn statics_stale(&self, f: &Frame) -> bool {
        let Some(st) = &self.statics_state else {
            return true;
        };
        if st.layout_generation != f.scene.layout_generation
            || st.layout_present != f.scene.layout.is_some()
            || st.layout_shape != shape(f.layout)
            || st.art != art_key(f.art)
            || st.has_host != self.host.is_some()
            || st.catalog_len != f.scene.catalog.as_ref().map_or(0, |c| c.len())
        {
            return true;
        }
        let Some(cat) = &f.scene.catalog else {
            return false;
        };
        st.decal_probe.iter().any(|(id, was)| {
            let now = cat.get(id).map(|e| (e.width, e.height, e.decal));
            now != *was
        })
    }

    /// Builds the static layer from scratch (`buildStatic`).
    pub(crate) fn rebuild_statics(&mut self, f: &Frame, text: &mut pa_text::TextSystem) {
        let layout = f.layout;
        let art = f.art;
        // What the art store could resolve is sampled BEFORE anything is asked of it: an image
        // that lands while this build runs (its fetch is on another thread) must differ from the
        // key stored below, or the layer is never rebuilt with it and a placed picture stays
        // missing until something else changes.
        let art_seen = art_key(art);
        let grids = art.grids();
        let solid = self.solid_frame(art);
        let mut out: Vec<Sprite> = Vec::with_capacity(layout.cell_count() + 64);
        let mut next_id = 0u64;
        let push = |out: &mut Vec<Sprite>, d: Draw| {
            out.push(d.build());
        };

        // 1. Ground (RENDER-16, RENDER-17).
        let mut cell_frames: HashMap<SheetCellRef, Option<AtlasRef>> = HashMap::new();
        let flat = |solid: Option<AtlasRef>, px: f64, py: f64, rgb: [u8; 3], id: u64| {
            solid.map(|s| {
                Draw::frame(&s, (px, py), FLOOR_DEPTH, SpriteKind::Ground, id)
                    .size(T, T)
                    .tint(tint_rgb(rgb))
            })
        };
        for i in 0..layout.cell_count() {
            let (col, row) = (i % layout.cols as usize, i / layout.cols as usize);
            let (px, py) = (col as f64 * T, row as f64 * T);
            let id = next_id;
            match ground_draw(layout, &grids, i) {
                GroundDraw::None => continue,
                GroundDraw::Flat => {
                    if let Some(d) = flat(solid, px, py, FLAT_FILL_RGB, id) {
                        push(&mut out, d);
                    }
                }
                GroundDraw::Error => {
                    if let Some(d) = flat(solid, px, py, ERROR_TILE_RGB, id) {
                        push(&mut out, d);
                    }
                }
                GroundDraw::Cell(cell) => {
                    let fr = *cell_frames
                        .entry(cell.clone())
                        .or_insert_with(|| art.tileset(&cell));
                    match fr {
                        Some(fr) => {
                            let mask = layout
                                .tile_flip
                                .as_ref()
                                .and_then(|v| v.get(i).copied().flatten())
                                .unwrap_or(0.0);
                            let o = cell_orientation(mask);
                            let mut d =
                                Draw::frame(&fr, (px, py), FLOOR_DEPTH, SpriteKind::Ground, id)
                                    .flips(o.flip_x, o.flip_y);
                            if o.angle != 0 {
                                d = d.origin(0.5, 0.5).rot(f64::from(o.angle));
                                d.pos = (px + 8.0, py + 8.0);
                            }
                            push(&mut out, d);
                        }
                        None => {
                            if let Some(d) = flat(solid, px, py, ERROR_TILE_RGB, id) {
                                push(&mut out, d);
                            }
                        }
                    }
                }
            }
            next_id += 1;
        }

        // 2. Decals (RENDER-18).
        let mut decal_probe: Vec<(String, Option<(f64, f64, bool)>)> = Vec::new();
        if let Some(cat) = &f.scene.catalog {
            let mut seen: HashSet<&str> = HashSet::new();
            for d in layout.decals.iter().flatten() {
                if seen.insert(d.id.as_str()) {
                    let e = cat.get(&d.id).map(|e| (e.width, e.height, e.decal));
                    decal_probe.push((d.id.clone(), e));
                }
            }
            for d in decal_instances(layout, cat) {
                // A decal is drawn at the art's own size, the placeholder included.
                let frame = match resolve_art(art, &d.sprite_id) {
                    Art::Frame(fr) | Art::Placeholder(fr) => fr,
                    Art::Nothing => continue,
                };
                let o = orientation_of(d.mirrored, d.flipped_vertically, d.flipped_diagonally);
                let mut dr = Draw::frame(&frame, (d.x, d.y), d.z_y, SpriteKind::Decal, next_id)
                    .flips(o.flip_x, o.flip_y);
                if o.angle != 0 {
                    dr = dr.origin(0.5, 0.5).rot(f64::from(o.angle));
                    dr.pos = (d.x + d.width / 2.0, d.y + d.height / 2.0);
                }
                push(&mut out, dr);
                next_id += 1;
            }
        }

        // 3. Placed images (RENDER-19): one texture per file, never culled.
        let mut used_images: HashSet<String> = HashSet::new();
        for pi in layout.images.iter().flatten() {
            if pi.src.is_empty() {
                continue;
            }
            used_images.insert(pi.src.clone());
            let id = next_id;
            next_id += 1;
            let Some(tex) = self.placed_texture(art, &pi.src) else {
                continue;
            };
            let angle = pi.angle.unwrap_or(0.0);
            let turned = angle != 0.0;
            let mut d = Draw::raw(
                TexRef::Texture(tex.id),
                [0.0, 0.0, tex.w as f32, tex.h as f32],
                (pi.x, if turned { pi.y + pi.height } else { pi.y }),
                (pi.width, pi.height),
                IMAGE_DEPTH,
                SpriteKind::Image,
                id,
            )
            .origin(0.0, if turned { 1.0 } else { 0.0 })
            .rot(angle)
            .flips(
                pi.flipped_horizontally == Some(true),
                pi.flipped_vertically == Some(true),
            )
            .alpha(pi.opacity.unwrap_or(1.0));
            d.flags.no_cull = true;
            push(&mut out, d);
        }
        self.release_placed_textures(&used_images);

        // 4. Walls (RENDER-20): edge pieces then face pieces, depth zY - 0.5.
        if art.has_tilesets() {
            for w in wall_instances(layout, &grids) {
                let Some(fr) = art.tileset(&w.cell) else {
                    continue;
                };
                let d = Draw::frame(&fr, (w.x, w.y), w.z_y - 0.5, SpriteKind::Wall, next_id);
                next_id += 1;
                push(&mut out, d);
            }
        }

        // 5. Text labels (RENDER-21): bottom-centre anchored, 1 px black stroke, depth = y.
        for pt in layout.texts.iter().flatten() {
            if pt.text.is_empty() {
                continue;
            }
            let id = next_id;
            next_id += 1;
            let family_css = pt
                .font_family
                .as_deref()
                .unwrap_or(pa_shared::consts::TEXT_LABEL_DEFAULT_FONT_FAMILY);
            let family = LabelFamily::from_css(family_css);
            let color = pt
                .color
                .as_deref()
                .map(crate::helmet::hex_to_rgba)
                .filter(|c| c[3] != 0)
                .unwrap_or([0, 0, 0, 255]);
            let size = pt.font_size.unwrap_or(8.0) as f32;
            // One packed frame per distinct label: a rebuild of the statics (a late image, a catalog reload)
            // must not leave a dead copy of every label in the shared atlas pages.
            let key = LabelKey {
                text: pt.text.clone(),
                size_bits: size.to_bits(),
                color,
                family: family_css.to_owned(),
            };
            let fr = match self.label_frames.get(&key) {
                Some(fr) => *fr,
                None => {
                    let img = rasterize_label(
                        text,
                        &pt.text,
                        LabelStyle {
                            size,
                            color,
                            stroke: Some([0, 0, 0, 255]),
                            max_width: None,
                            family,
                        },
                    );
                    let img = phaser_label_box(text, img, &pt.text, size, family);
                    let Some(fr) = art.pack_image(&RgbaImage {
                        width: img.width,
                        height: img.height,
                        pixels: img.pixels,
                    }) else {
                        continue;
                    };
                    self.label_frames.insert(key, fr);
                    fr
                }
            };
            let mut d = Draw::frame(&fr, (pt.x, pt.y), pt.y, SpriteKind::Label, id)
                .origin(0.5, 1.0)
                .rot(pt.angle.unwrap_or(0.0));
            d.flags = SpriteFlags {
                no_cull: true,
                ..d.flags
            };
            push(&mut out, d);
        }

        out.retain(|s| s.alpha != 0.0);
        self.statics = out;
        self.statics_generation += 1;
        self.statics_state = Some(StaticsState {
            layout_generation: f.scene.layout_generation,
            layout_present: f.scene.layout.is_some(),
            layout_shape: shape(layout),
            art: art_seen,
            catalog_len: f.scene.catalog.as_ref().map_or(0, |c| c.len()),
            has_host: self.host.is_some(),
            decal_probe,
        });
    }

    /// The standalone texture of a placed image, created once per file.
    fn placed_texture(&mut self, art: &ArtStore, src: &str) -> Option<OwnedTexture> {
        if let Some(t) = self.placed_textures.get(src) {
            return Some(*t);
        }
        let img = art.placed_image(src)?;
        let host = self.host.as_deref_mut()?;
        let id = host.create(img.width, img.height, &img.pixels, Sampling::Nearest)?;
        let t = OwnedTexture {
            id,
            w: img.width,
            h: img.height,
        };
        self.placed_textures.insert(src.to_owned(), t);
        Some(t)
    }

    /// Frees the textures of images the map no longer places.
    fn release_placed_textures(&mut self, used: &HashSet<String>) {
        let gone: Vec<String> = self
            .placed_textures
            .keys()
            .filter(|k| !used.contains(*k))
            .cloned()
            .collect();
        for k in gone {
            if let (Some(t), Some(h)) = (self.placed_textures.remove(&k), self.host.as_deref_mut())
            {
                h.remove(t.id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use pa_text::{FontSet, LabelFamily, LabelStyle, TextSystem, rasterize_label};

    use super::phaser_label_box;

    fn system() -> TextSystem {
        let dir =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../pa-text/tests/fonts");
        let font: Arc<[u8]> = std::fs::read(dir.join("FSPixelSansUnicode-Regular.ttf"))
            .unwrap()
            .into();
        TextSystem::new(FontSet {
            bundled: vec![font],
            system_fallback: false,
            ..Default::default()
        })
    }

    /// `Text('Hello')` in Phaser 4.2.1 on headless Chromium (`--font-render-hinting=none`, FS Pixel Sans, stroke 1),
    /// from `oracle/capture-geometry.mjs`'s browser: size, width, height. The height is `ascent + descent + 1` of
    /// the ink of `|MÉqgy`, the width `ceil(advance + 1)`.
    const PHASER: [(f32, u32, u32); 10] = [
        (6.0, 10, 6),
        (8.0, 12, 7),
        (10.0, 15, 9),
        (12.0, 18, 10),
        (14.0, 21, 11),
        (16.0, 23, 12),
        (20.0, 29, 16),
        (24.0, 34, 18),
        (32.0, 45, 23),
        (48.0, 67, 34),
    ];

    #[test]
    fn render_21_a_map_label_has_the_box_phaser_gives_its_text() {
        let mut sys = system();
        let mut got = Vec::new();
        for (size, _, _) in PHASER {
            let style = LabelStyle {
                size,
                color: [255, 255, 255, 255],
                stroke: Some([0, 0, 0, 255]),
                max_width: None,
                family: LabelFamily::Pixel,
            };
            let raw = rasterize_label(&mut sys, "Hello", style);
            let img = phaser_label_box(&mut sys, raw, "Hello", size, LabelFamily::Pixel);
            got.push((size, img.width, img.height));
        }
        assert_eq!(
            got,
            PHASER.to_vec(),
            "(size, width, height) of a `Hello` label"
        );
    }
}
