//! The GPU core on wgpu 30 (wave 1), knowing nothing about the game: adapter selection, 1024²
//! atlas pages, standalone LINEAR/NEAREST/REPEAT textures, one pipeline, the persistent static
//! layer, the display list order, the RENDER-26 cull, roundPixels snapping, the CSS-pixel
//! offscreen target with NEAREST blit or PNG readback, the frame guard and geometry capture.
//!
//! Depth ties are broken deterministically: depth, then kind, then id (D13, DEV-23), not by
//! Phaser's history-dependent stable sort ([`sort::phaser_stable_sort`] keeps that behaviour as a
//! tested reference).
//!
//! Map of the crate:
//! * [`gpu`] — adapter, device, queue, shared bind layout and samplers.
//! * [`atlas`] — pages and standalone textures (premultiplied on upload, no CPU copy).
//! * [`project`] — the camera matrix, snapping (RENDER-07) and visibility, ported with Phaser's
//!   f32/f64 behaviour.
//! * [`cull`] — RENDER-26's quantised recompute.
//! * [`sort`] — the draw order (RENDER-25).
//! * [`renderer`] — the frame: statics layer, dynamic sort and merge, draw, blit, readback, guard.

pub mod atlas;
pub mod cull;
pub mod gpu;
pub mod project;
pub mod renderer;
pub mod sort;
mod types;

pub use atlas::{ATLAS_PAGE_SIZE, AtlasPages};
pub use gpu::Gpu;
pub use project::{is_visible, snap};
pub use renderer::{Renderer, TARGET_FORMAT, decode_png, encode_png};
pub use sort::{phaser_stable_sort, sort_display};
pub use types::*;

/// Clear colour `#171514` (RENDER-01, RENDER-54).
pub const CLEAR_RGBA: [u8; 4] = [0x17, 0x15, 0x14, 0xff];

/// Render errors.
#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    /// No adapter (tests must fail loudly, never skip).
    #[error("no GPU adapter available")]
    NoAdapter,
    /// Device request failed.
    #[error("device: {0}")]
    Device(String),
    /// Surface failure.
    #[error("surface: {0}")]
    Surface(String),
    /// Reading the target back, or encoding/decoding its PNG, failed.
    #[error("readback: {0}")]
    Readback(String),
}

/// Backend preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BackendChoice {
    /// Vulkan/Metal/DX12, LowPower.
    #[default]
    Primary,
    /// The GL backend (`--gl`; the memory lever, risk 3).
    Gl,
}
