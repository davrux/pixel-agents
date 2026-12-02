//! Plain data shared by every module: ids, sprites, the display list, per-frame counters.

/// Index of an atlas page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PageId(pub u32);

/// Pixel rect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Rect {
    /// x.
    pub x: u32,
    /// y.
    pub y: u32,
    /// w.
    pub w: u32,
    /// h.
    pub h: u32,
}

/// Sampling mode of a standalone texture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sampling {
    /// TV pictures: every quad drawn from this texture is filtered LINEAR.
    Linear,
    /// Pixel art.
    Nearest,
    /// The rain/beam tile (GL_REPEAT over a whole texture), sampled NEAREST.
    Repeat,
}

/// A standalone texture (outside the atlas). Ids are never reused within one [`crate::AtlasPages`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextureId(pub u32);

/// What a sprite samples from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TexRef {
    /// An atlas page.
    Page(PageId),
    /// A standalone texture.
    Texture(TextureId),
}

/// Sprite flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SpriteFlags {
    /// Mirror the picture in the quad's own frame (x). Geometry is untouched: the quad names the
    /// drawn region and the texture coordinates swap, which is what Phaser's negative scale gives
    /// for the same region. A flipped sprite is never snapped (RENDER-07).
    pub flip_x: bool,
    /// Mirror y (see `flip_x`).
    pub flip_y: bool,
    /// LINEAR sampling for this quad (a texture created `Sampling::Linear` implies it).
    pub linear: bool,
    /// Additive blend.
    pub additive: bool,
    /// Skip roundPixels snapping even when the transform is a pure translation.
    pub no_snap: bool,
    /// A STATIC that RENDER-26 must never cull (placed images and map text labels). Ignored for
    /// `DisplayList::sorted`, which is never culled.
    pub no_cull: bool,
}

/// Tie-break kind for equal depths (DEV-23). The variant ORDER is the order Phaser's display list
/// had on first load, so a tie between two kinds resolves the way the TypeScript client's list
/// order did when it was built: statics (ground, decals, placed images, walls, text labels) first,
/// then furniture, then the entity kinds in the creation order `PhaserRenderer.update` uses
/// (karts, characters, pets), then effects and overlays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SpriteKind {
    /// Ground cells and the flat fills.
    Ground,
    /// Decals (flat and standing).
    Decal,
    /// Placed images.
    Image,
    /// Wall pieces.
    Wall,
    /// Map text labels.
    Label,
    /// Furniture.
    Furniture,
    /// Karts.
    Kart,
    /// Characters.
    Character,
    /// Pets.
    Pet,
    /// Effects and overlays (warp, scuffle, TV layers, bubbles, markers, badges).
    Effect,
}

/// One quad.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sprite {
    /// Source texture.
    pub tex: TexRef,
    /// Source rect in px (for REPEAT, may exceed the texture).
    pub src: [f32; 4],
    /// World quad corners of the DRAWN region, in the order of the source rect's corners
    /// (TL, TR, BR, BL), px. A rotated sprite has rotated corners; a flip does not move them.
    pub quad: [[f32; 2]; 4],
    /// Depth.
    pub depth: f64,
    /// Tie-break kind.
    pub kind: SpriteKind,
    /// Tie-break id (stable per entity; for statics, the creation index).
    pub id: u64,
    /// Tint multiply RGB (0..1, quantised to 8 bits like Phaser's packed tint).
    pub tint: [f32; 3],
    /// Alpha (quantised like Phaser's `getTintAppendFloatAlpha`: truncated to 8 bits).
    pub alpha: f32,
    /// Flags.
    pub flags: SpriteFlags,
}

/// A frame's content: statics (culled, persistent) and the dynamic rest.
#[derive(Debug, Clone, Default)]
pub struct DisplayList {
    /// Ground, decals, wall pieces (and any never-culled static flagged `no_cull`). Sorted ONCE
    /// when `statics_generation` changes, culled by RENDER-26, then merged with `sorted` by depth.
    pub statics: Vec<Sprite>,
    /// Bumped by the producer whenever `statics` changed. Equal generation means "same content".
    pub statics_generation: u64,
    /// Everything else (furniture, entities, overlays); sorted by the renderer each frame and never
    /// culled.
    pub sorted: Vec<Sprite>,
}

/// Camera as the renderer sees it (pa-motion owns the behaviour). Phaser's convention:
/// `scroll` is the world coordinate of the viewport's top-left corner in UNZOOMED space, so the
/// world point under the screen centre is `(scroll_x + W/2, scroll_y + H/2)` and the screen
/// position of a world point is `W/2 + (wx - midX) * zoom`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    /// Scroll x.
    pub scroll_x: f64,
    /// Scroll y.
    pub scroll_y: f64,
    /// Zoom.
    pub zoom: f64,
    /// Viewport width in CSS px.
    pub width: u32,
    /// Viewport height in CSS px.
    pub height: u32,
}

/// Where a frame goes.
pub enum Target<'a> {
    /// The offscreen CSS-px texture, then NEAREST-blitted into this swapchain view. The view's
    /// format may be sRGB or not; the blit compensates so the swapchain bytes equal the offscreen
    /// bytes either way.
    Surface(&'a wgpu::TextureView),
    /// Offscreen only (headless); read back with [`crate::Renderer::read_back_png`].
    Offscreen,
}

/// Per-frame counters (perf overlay, `--perf-probe`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FrameStats {
    /// Sprites submitted.
    pub drawn: u32,
    /// Statics culled by RENDER-26.
    pub culled: u32,
    /// CPU time building and submitting, ms.
    pub cpu_ms: f64,
    /// The frame was skipped by the frame guard (RENDER-47).
    pub skipped: bool,
    /// Sprites dropped because their texture does not exist (art still in flight draws nothing, DEV-07).
    pub missing_art: u32,
}

/// One captured quad for the geometry oracle.
#[derive(Debug, Clone, PartialEq)]
pub struct CapturedQuad {
    /// Depth.
    pub depth: f64,
    /// Source rect.
    pub src: [f32; 4],
    /// Snapped screen corners (TL, TR, BR, BL of the sprite's quad; a flip does not reorder them).
    pub quad: [[f32; 2]; 4],
    /// Alpha.
    pub alpha: f32,
    /// Tint.
    pub tint: [f32; 3],
    /// Flags.
    pub flags: SpriteFlags,
    /// Texture.
    pub tex: TexRef,
    /// Tie-break kind.
    pub kind: SpriteKind,
    /// Tie-break id.
    pub id: u64,
}
