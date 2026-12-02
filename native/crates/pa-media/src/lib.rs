//! Image bytes in and out (wave 1): PNG decode with oracle-settled colour handling, a byte-exact
//! port of `client/src/media/gifDecode.ts`, the television picture packer and its geometry
//! helpers, PNG encode, and (feature `segment`) the person segmenter for background filters.
//!
//! Everything here is a pure function of bytes: no I/O, no threads, no global state. The packer
//! and the segmenter are meant to run off the UI thread (CONFERENCE-129); this crate never spawns
//! one, the caller decides.
//!
//! | module | what | feature IDs |
//! |---|---|---|
//! | [`png`] | `decode_png` (straight RGBA8, Chromium's colour rules), `quantise_premultiplied`, `encode_png` | CONFERENCE-120, 127 |
//! | [`gif`] | `parse_gif` / `render_gif` / `decode_gif`, the `gifDecode.ts` port | CONFERENCE-125, 126, EDITORS-63 |
//! | [`tv`] | `pack_picture`, `tv_grid`, `tv_frame_rect`, `tv_frame_delay`, `thin_frames`, `fit_frame`, rect parsing, world rect, playback clock | SHAREDLOGIC-23, 24, CONFERENCE-120..129, EDITORS-62, 64 |
//! | `segment` | `SelfieSegmenter` (feature `segment`) | gate S7 |
//!
//! Every result is checked against the unchanged TypeScript, Chromium or MediaPipe: the recorded
//! fixtures are in `tests/fixtures` and `tools/fixtures.sh` regenerates them (see its header).
//! Deviations are in `native/docs/OPEN.md` as `DEV-MEDIA-n`.

// Pixel buffers are `Vec<u8>` of arbitrary length walked four bytes at a time; `chunks_exact(4)` says
// that at least as clearly as `as_chunks::<4>()` plus its remainder, and is what every pixel loop
// in this crate uses.
#![allow(clippy::chunks_exact_to_as_chunks)]

pub mod gif;
pub mod png;
pub mod tv;

#[cfg(feature = "segment")]
pub mod segment;

mod color;
mod resize;
mod still;

pub use png::encode_png;
pub use still::decode_still;

/// Straight (non-premultiplied) RGBA8 image.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RgbaImage {
    /// Width px.
    pub width: u32,
    /// Height px.
    pub height: u32,
    /// `width * height * 4` bytes, row-major.
    pub pixels: Vec<u8>,
}

impl RgbaImage {
    /// A transparent image.
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            pixels: vec![0; width as usize * height as usize * 4],
        }
    }

    /// The pixel at `(x, y)` as `[r, g, b, a]`.
    ///
    /// # Panics
    /// If the coordinates are outside the image.
    pub fn get(&self, x: u32, y: u32) -> [u8; 4] {
        let i = (y as usize * self.width as usize + x as usize) * 4;
        [
            self.pixels[i],
            self.pixels[i + 1],
            self.pixels[i + 2],
            self.pixels[i + 3],
        ]
    }
}

/// Errors of the image paths. The `Display` text of the first three is what the television dialog
/// shows, taken from `client/src/media/tvPicture.ts`.
#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    /// Input is larger than the documented bound.
    #[error("That file is too big (50 MB at most).")]
    TooLarge(usize),
    /// Not a picture any decoder here opens.
    #[error("That file is not a picture this browser can open.")]
    Unsupported,
    /// A GIF the decoder rejected; the message is the TypeScript decoder's.
    #[error("{0}")]
    Gif(#[from] gif::GifError),
    /// Decoder rejected the data.
    #[error("decode failed: {0}")]
    Decode(String),
    /// Encoder failed.
    #[error("encode failed: {0}")]
    Encode(String),
}

/// The first frame of a picture of any format a browser opens (`createImageBitmap`), upright and as
/// straight RGBA: PNG, JPEG, WebP, BMP, ICO, and the first frame of a GIF.
pub fn decode_picture(bytes: &[u8]) -> Result<RgbaImage, MediaError> {
    if bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        return gif::decode_gif(bytes)?
            .into_iter()
            .next()
            .map(|f| f.image)
            .ok_or(MediaError::Unsupported);
    }
    still::decode_still(bytes)
}
