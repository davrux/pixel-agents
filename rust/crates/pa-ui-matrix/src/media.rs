//! Pictures as egui textures (MATRIX-44, 74, 75): message pictures, avatars, the lightbox, and
//! animated GIFs.
//!
//! The service decodes the first frame of a picture; an animated GIF is fetched a second time as
//! raw bytes (`gif:<key>`) and its frames decoded off the frame loop. Textures are kept until
//! sign-out like the TypeScript's object URLs, with an LRU cap so a long scroll through a picture
//! channel cannot grow GPU memory without bound.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bevy::tasks::Task;
use bevy_egui::egui::{self, ColorImage, TextureHandle, TextureOptions};
use pa_matrix::media::RgbaImage;
use pa_matrix::model::attach::{FileContent, ImageContent, media_key_of};
use pa_matrix::{MatrixCommand, Media};

/// The longest side a texture gets (bigger pictures are scaled down once).
pub const MAX_TEXTURE_SIDE: u32 = 2048;
/// Pictures kept as textures at most.
pub const MAX_TEXTURES: usize = 400;
/// Frames of an animated GIF at most.
pub const MAX_GIF_FRAMES: usize = 300;
/// Pixels over all frames of one GIF at most.
pub const MAX_GIF_PIXELS: u64 = 64 * 1024 * 1024;
/// Avatar thumbnails are asked for at this size.
pub const AVATAR_PX: u32 = 64;

/// A loaded picture.
pub struct Pic {
    /// The first frame.
    pub tex: TextureHandle,
    /// Its size in pixels (as drawn: after any downscale).
    pub size: [usize; 2],
    /// Further frames with their delays (seconds); empty for a still.
    pub frames: Vec<(TextureHandle, f64)>,
    /// The sum of the delays.
    pub period: f64,
}

impl Pic {
    /// The texture to draw at `now` (seconds) and how long until the next frame.
    pub fn frame_at(&self, now: f64) -> (&TextureHandle, Option<f64>) {
        if self.frames.is_empty() || self.period <= 0.0 {
            return (&self.tex, None);
        }
        let mut t = now % self.period;
        for (tex, d) in &self.frames {
            if t < *d {
                return (tex, Some(d - t));
            }
            t -= d;
        }
        (&self.frames[0].0, Some(self.frames[0].1))
    }
}

/// A picture's state.
pub enum PicState {
    /// Requested.
    Loading,
    /// Decoded, waiting for the draw system to upload it.
    Decoded(Arc<RgbaImage>),
    /// On the GPU.
    Ready(Pic),
    /// Failed (raw message, MATRIX-101).
    Failed(String),
}

type Frames = Vec<(ColorImage, f64)>;

/// A finished file download: the bytes or the display-ready error.
pub type FileResult = Result<Arc<Vec<u8>>, String>;

/// All media of the panel.
#[derive(Default)]
pub struct MediaStore {
    pics: HashMap<String, PicState>,
    used: HashMap<String, u64>,
    tick: u64,
    gif_tasks: HashMap<String, Task<Option<Frames>>>,
    gif_frames: HashMap<String, Frames>,
    /// File downloads running (by media key).
    pub downloading: HashSet<String>,
    /// File download errors (by media key).
    pub file_errors: HashMap<String, String>,
    /// Pictures fetched to be copied to the clipboard (`copy:<key>`), until the copy happens.
    copies: HashMap<String, Arc<RgbaImage>>,
}

/// The media key of a picture.
pub fn image_key(c: &ImageContent) -> String {
    media_key_of(c.url.as_deref(), c.file.as_ref())
}

/// The media key of a file.
pub fn file_key(c: &FileContent) -> String {
    media_key_of(c.url.as_deref(), c.file.as_ref())
}

/// A picture asked for as a file (the GIF frames, the lightbox's Save).
pub fn image_as_file(c: &ImageContent) -> FileContent {
    FileContent {
        msgtype: "m.image".into(),
        body: c.body.clone(),
        mimetype: c.mimetype.clone(),
        size: c.size,
        url: c.url.clone(),
        file: c.file.clone(),
    }
}

impl MediaStore {
    /// Forgets everything (sign-out).
    pub fn clear(&mut self) {
        *self = MediaStore::default();
    }

    /// The state of a picture, if it was asked for.
    pub fn pic(&mut self, key: &str) -> Option<&PicState> {
        self.tick += 1;
        if self.pics.contains_key(key) {
            self.used.insert(key.to_owned(), self.tick);
        }
        self.pics.get(key)
    }

    /// Asks for a message picture once (and its frames when it is a GIF).
    pub fn want_image(&mut self, c: &ImageContent, out: &mut Vec<MatrixCommand>) {
        let key = image_key(c);
        if key.is_empty() || self.pics.contains_key(&key) {
            return;
        }
        self.pics.insert(key.clone(), PicState::Loading);
        out.push(MatrixCommand::FetchImage {
            key: key.clone(),
            content: c.clone(),
        });
        if c.mimetype == "image/gif" {
            out.push(MatrixCommand::FetchFile {
                key: format!("gif:{key}"),
                content: image_as_file(c),
            });
        }
    }

    /// Asks for an avatar thumbnail once (it arrives under the mxc).
    pub fn want_avatar(&mut self, mxc: &str, out: &mut Vec<MatrixCommand>) {
        if !mxc.starts_with("mxc://") || self.pics.contains_key(mxc) {
            return;
        }
        self.pics.insert(mxc.to_owned(), PicState::Loading);
        out.push(MatrixCommand::FetchAvatar {
            mxc: mxc.to_owned(),
            px: Some(AVATAR_PX),
        });
    }

    /// Asks for a room picture at full size (MATRIX-46), under `full:<mxc>`.
    pub fn want_full(&mut self, mxc: &str, out: &mut Vec<MatrixCommand>) -> String {
        let key = format!("full:{mxc}");
        if !self.pics.contains_key(&key) {
            self.pics.insert(key.clone(), PicState::Loading);
            out.push(MatrixCommand::FetchImage {
                key: key.clone(),
                content: ImageContent {
                    body: "picture".into(),
                    mimetype: String::new(),
                    size: 0.0,
                    w: None,
                    h: None,
                    url: Some(mxc.to_owned()),
                    file: None,
                },
            });
        }
        key
    }

    /// Keeps a picture for the clipboard.
    pub fn put_copy(&mut self, key: String, img: Arc<RgbaImage>) {
        self.copies.insert(key, img);
    }

    /// Takes a picture kept for the clipboard.
    pub fn take_copy(&mut self, key: &str) -> Option<Arc<RgbaImage>> {
        self.copies.remove(key)
    }

    /// Forgets a failed picture so the next draw asks again (click to retry).
    pub fn retry(&mut self, key: &str) {
        if matches!(self.pics.get(key), Some(PicState::Failed(_))) {
            self.pics.remove(key);
        }
    }

    /// A media answer. Returns the bytes of a finished file download (`save:`/`copy:` keys are the
    /// caller's) so the plugin can hand them on.
    pub fn on_media(&mut self, key: String, result: Result<Media, String>) -> Option<(String, FileResult)> {
        if let Some(k) = key.strip_prefix("gif:") {
            if let Ok(Media::Bytes(b)) = result {
                let k = k.to_owned();
                let task = pa_client_core::http::compute(move || decode_gif(&b));
                self.gif_tasks.insert(k, task);
            }
            return None;
        }
        match result {
            Ok(Media::Image(img)) => {
                self.pics.insert(key, PicState::Decoded(img));
                None
            }
            Ok(Media::Bytes(b)) => Some((key, Ok(b))),
            Err(e) => match self.pics.get_mut(&key) {
                Some(state) => {
                    *state = PicState::Failed(e);
                    None
                }
                None => Some((key, Err(e))),
            },
        }
    }

    /// Uploads decoded pictures and finished GIF frames; evicts the least recently drawn beyond the
    /// cap. Call once per frame from the draw system.
    pub fn upload(&mut self, ctx: &egui::Context) {
        let done: Vec<String> = self
            .gif_tasks
            .iter_mut()
            .filter_map(|(k, t)| pa_client_core::http::poll(t).map(|f| (k.clone(), f)))
            .map(|(k, f)| {
                if let Some(f) = f {
                    self.gif_frames.insert(k.clone(), f);
                }
                k
            })
            .collect();
        for k in done {
            self.gif_tasks.remove(&k);
        }
        let keys: Vec<String> = self
            .pics
            .iter()
            .filter(|(_, s)| matches!(s, PicState::Decoded(_)))
            .map(|(k, _)| k.clone())
            .collect();
        for k in keys {
            let Some(PicState::Decoded(img)) = self.pics.remove(&k) else {
                continue;
            };
            let ci = to_color_image(&img);
            let size = ci.size;
            let tex = ctx.load_texture(format!("pa-mx/{k}"), ci, TextureOptions::LINEAR);
            self.pics.insert(
                k.clone(),
                PicState::Ready(Pic {
                    tex,
                    size,
                    frames: Vec::new(),
                    period: 0.0,
                }),
            );
            self.used.insert(k, self.tick);
        }
        let ready: Vec<String> = self
            .gif_frames
            .keys()
            .filter(|k| matches!(self.pics.get(*k), Some(PicState::Ready(_))))
            .cloned()
            .collect();
        for k in ready {
            let Some(frames) = self.gif_frames.remove(&k) else {
                continue;
            };
            if let Some(PicState::Ready(p)) = self.pics.get_mut(&k) {
                let mut period = 0.0;
                p.frames = frames
                    .into_iter()
                    .enumerate()
                    .map(|(i, (ci, d))| {
                        period += d;
                        (
                            ctx.load_texture(format!("pa-mx/{k}#{i}"), ci, TextureOptions::LINEAR),
                            d,
                        )
                    })
                    .collect();
                p.period = period;
            }
        }
        if self.pics.len() > MAX_TEXTURES {
            let mut by_age: Vec<(String, u64)> = self
                .pics
                .keys()
                .filter(|k| matches!(self.pics.get(*k), Some(PicState::Ready(_))))
                .map(|k| (k.clone(), self.used.get(k).copied().unwrap_or(0)))
                .collect();
            by_age.sort_by_key(|(_, t)| *t);
            let excess = self.pics.len() - MAX_TEXTURES;
            for (k, _) in by_age.into_iter().take(excess) {
                self.pics.remove(&k);
                self.used.remove(&k);
            }
        }
    }
}

fn scaled(w: u32, h: u32) -> (u32, u32) {
    let side = w.max(h);
    if side <= MAX_TEXTURE_SIDE {
        return (w, h);
    }
    let f = f64::from(MAX_TEXTURE_SIDE) / f64::from(side);
    (
        ((f64::from(w) * f).round() as u32).max(1),
        ((f64::from(h) * f).round() as u32).max(1),
    )
}

/// A decoded picture as an egui image, scaled down to [`MAX_TEXTURE_SIDE`].
pub fn to_color_image(img: &RgbaImage) -> ColorImage {
    let (w, h) = scaled(img.width, img.height);
    if (w, h) == (img.width, img.height) {
        return ColorImage::from_rgba_unmultiplied([img.width as usize, img.height as usize], &img.pixels);
    }
    match image::RgbaImage::from_raw(img.width, img.height, img.pixels.clone()) {
        Some(src) => {
            let small = image::imageops::resize(&src, w, h, image::imageops::FilterType::Triangle);
            ColorImage::from_rgba_unmultiplied([w as usize, h as usize], small.as_raw())
        }
        None => ColorImage::new([1, 1], vec![egui::Color32::TRANSPARENT]),
    }
}

/// The frames of an animated GIF (`None` for a still or anything undecodable). Delays under 20 ms
/// are drawn at 100 ms, as browsers do.
pub fn decode_gif(bytes: &[u8]) -> Option<Frames> {
    use image::AnimationDecoder;
    let dec = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(bytes)).ok()?;
    let mut out = Vec::new();
    let mut pixels: u64 = 0;
    for f in dec.into_frames() {
        let f = f.ok()?;
        let (n, d) = f.delay().numer_denom_ms();
        let ms = if d == 0 { 0.0 } else { f64::from(n) / f64::from(d) };
        let secs = if ms < 20.0 { 0.1 } else { ms / 1000.0 };
        let buf = f.into_buffer();
        pixels += u64::from(buf.width()) * u64::from(buf.height());
        if pixels > MAX_GIF_PIXELS || out.len() >= MAX_GIF_FRAMES {
            break;
        }
        let img = RgbaImage {
            width: buf.width(),
            height: buf.height(),
            pixels: buf.into_raw(),
        };
        out.push((to_color_image(&img), secs));
    }
    (out.len() > 1).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaling_keeps_aspect() {
        assert_eq!(scaled(100, 50), (100, 50));
        assert_eq!(scaled(4096, 1024), (2048, 512));
        assert_eq!(scaled(10, 40960), (1, 2048));
    }

    #[test]
    fn a_still_gif_has_no_frames() {
        // 1×1 GIF.
        let gif: &[u8] = &[
            0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 1, 0, 1, 0, 0x80, 0, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0x2c, 0, 0, 0, 0, 1,
            0, 1, 0, 0, 2, 2, 0x44, 1, 0, 0x3b,
        ];
        assert!(decode_gif(gif).is_none());
        assert!(decode_gif(b"nope").is_none());
    }
}
