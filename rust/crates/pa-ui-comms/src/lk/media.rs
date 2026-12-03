//! The one type of `pa-media` the engine needs: a straight RGBA8 image (camera frames, generated
//! backgrounds). Copied from `native/crates/pa-media` so this crate does not pull the media stack.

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

    /// The pixel at `(x, y)` as `[r, g, b, a]`. Panics outside the image.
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
