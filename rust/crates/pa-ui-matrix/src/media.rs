//! Pictures as egui textures (MATRIX-44, 74, 75): message pictures, avatars, the lightbox, and
//! animated GIFs.
//!
//! The service decodes the first frame of a picture; an animated GIF is fetched a second time as
//! raw bytes (`gif:<key>`) and its frames decoded off the frame loop.
//!
//! What bounds the textures, three ways, because a client that stays open for days and visits a
//! room after room must not grow with every picture it ever showed:
//! * a byte budget ([`TEXTURE_BUDGET_BYTES`]): the least recently drawn picture goes first, except
//!   what was drawn in the previous frame (a screenful larger than the budget is kept, the budget
//!   is soft for what is on screen) and avatars (a few KB each, drawn everywhere);
//! * a size: a timeline picture is scaled to [`TIMELINE_SIDE`], what the timeline can draw it at,
//!   and only the viewer (`view:<key>` for a message's picture, `full:<mxc>` for a room's) gets [`MAX_TEXTURE_SIDE`];
//! * the room: leaving a room (or closing the dock) releases the pictures only that room showed
//!   after [`ROOM_RELEASE_GRACE_SECS`], so flipping between two rooms never fetches again.
//! The count cap [`MAX_TEXTURES`] stays as the last bound. A released picture that scrolls back
//! into view is fetched and decoded again (the service keeps the compressed bytes) and its box
//! keeps the event's size meanwhile.
//!
//! A picture is a Bevy `Image` with `RenderAssetUsages::RENDER_WORLD`, registered with bevy_egui as
//! a USER texture, not an egui-managed one (`Context::load_texture`): bevy_egui keeps two CPU
//! copies of every managed texture beside the GPU one (the `ColorImage` and a main-world `Image`),
//! which for a 2048 px picture is 2 × 12 MB of anon held for nothing. A render-world-only image
//! hands its pixels to the GPU upload and keeps none. The [`Tex`] owns the only strong handle, so
//! dropping it frees the asset, and bevy_egui's `free_egui_textures_system` then drops the id.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bevy::asset::{AssetId, RenderAssetUsages};
use bevy::image::{ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::{Assets, Handle, Image};
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::tasks::Task;
use bevy_egui::egui::{self, Color32, TextureId};
use pa_matrix::media::RgbaImage;
use pa_matrix::model::attach::{FileContent, ImageContent, media_key_of};
use pa_matrix::{MatrixCommand, Media};

/// The longest side the viewer's texture gets (bigger pictures are scaled down once).
pub const MAX_TEXTURE_SIDE: u32 = 2048;
/// The longest side a timeline picture gets. The timeline draws a picture at most 18 rem (360
/// points) wide, or the dock's width below 23 rem (under 460), and 16 rem high, so 1024 pixels
/// are 2.3 times the widest box at scale 1 and still cover a 2x display.
pub const TIMELINE_SIDE: u32 = 1024;
/// The bytes (width x height x 4, every GIF frame counted) of picture textures kept at most, over
/// everything but avatars. A 4032x3024 photo costs 3 MB as a timeline picture (12.6 MB at 2048),
/// so ten fit; a screen shows three or four.
pub const TEXTURE_BUDGET_BYTES: usize = 32 * 1024 * 1024;
/// How long after a room is left its pictures are kept for a quick way back (seconds).
pub const ROOM_RELEASE_GRACE_SECS: f64 = 30.0;
/// Pictures kept as textures at most, whatever they weigh.
pub const MAX_TEXTURES: usize = 400;
/// Frames of an animated GIF at most.
pub const MAX_GIF_FRAMES: usize = 300;
/// Pixels over all frames of one GIF at most.
pub const MAX_GIF_PIXELS: u64 = 64 * 1024 * 1024;
/// Avatar thumbnails are asked for at this size.
pub const AVATAR_PX: u32 = 64;

/// One picture on the GPU: the strong handle that keeps its image alive, and the egui id to draw it
/// with. Dropping it frees both (the id one frame later, when nothing draws it any more).
pub struct Tex {
    _image: Handle<Image>,
    id: TextureId,
    bytes: usize,
}

impl Tex {
    /// The id to paint with.
    pub fn id(&self) -> TextureId {
        self.id
    }
}

/// Pixels ready for the GPU: premultiplied RGBA (what egui's own textures hold, so a picture with
/// alpha blends as it did on the managed path) and the size.
pub struct Pixels {
    rgba: Vec<u8>,
    size: [usize; 2],
}

/// A loaded picture.
pub struct Pic {
    /// The first frame.
    pub tex: Tex,
    /// Its size in pixels (as drawn: after any downscale).
    pub size: [usize; 2],
    /// Further frames with their delays (seconds); empty for a still.
    pub frames: Vec<(Tex, f64)>,
    /// The sum of the delays.
    pub period: f64,
}

impl Pic {
    /// What its textures hold on the GPU.
    pub fn bytes(&self) -> usize {
        self.tex.bytes + self.frames.iter().map(|(t, _)| t.bytes).sum::<usize>()
    }

    /// The texture to draw at `now` (seconds) and how long until the next frame.
    pub fn frame_at(&self, now: f64) -> (&Tex, Option<f64>) {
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

type Frames = Vec<(Pixels, f64)>;

/// A finished file download: the bytes or the display-ready error.
pub type FileResult = Result<Arc<Vec<u8>>, String>;

/// All media of the panel.
#[derive(Default)]
pub struct MediaStore {
    pics: HashMap<String, PicState>,
    used: HashMap<String, u64>,
    tick: u64,
    /// `tick` at the end of the previous [`MediaStore::upload`]: what was drawn since is on screen.
    settled: u64,
    /// Avatar thumbnails: never evicted by the byte budget or released with a room.
    avatars: HashSet<String>,
    /// The rooms that drew each picture ("" for a draw outside any room); the picture goes with the
    /// last of them.
    shown: HashMap<String, Vec<String>>,
    /// Rooms that were left, and when their pictures go.
    leaving: HashMap<String, f64>,
    /// The room being drawn, and the time of this frame.
    room: Option<String>,
    now: f64,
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
            match self.used.get_mut(key) {
                Some(t) => *t = self.tick,
                None => {
                    self.used.insert(key.to_owned(), self.tick);
                }
            }
            if !self.avatars.contains(key) {
                let room = self.room.as_deref().unwrap_or("");
                match self.shown.get_mut(key) {
                    Some(rooms) => {
                        if !rooms.iter().any(|r| r == room) {
                            rooms.push(room.to_owned());
                        }
                    }
                    None => {
                        self.shown.insert(key.to_owned(), vec![room.to_owned()]);
                    }
                }
            }
        }
        self.pics.get(key)
    }

    /// The state of a picture without counting it as drawn (a row's height, off screen).
    pub fn peek(&self, key: &str) -> Option<&PicState> {
        self.pics.get(key)
    }

    /// Tells the store which room is being drawn (`None`: none, or its dock is closed) and the time
    /// of this frame. Leaving a room starts the clock on the pictures only it showed; coming back
    /// within the grace stops it.
    pub fn set_room(&mut self, room: Option<&str>, now: f64) {
        self.now = now;
        if self.room.as_deref() == room {
            return;
        }
        if let Some(old) = self.room.take() {
            self.leaving.insert(old, now + ROOM_RELEASE_GRACE_SECS);
        }
        if let Some(r) = room {
            self.leaving.remove(r);
        }
        self.room = room.map(str::to_owned);
    }

    /// Asks for a message picture once (and its frames when it is a GIF).
    pub fn want_image(&mut self, c: &ImageContent, out: &mut Vec<MatrixCommand>) {
        let key = image_key(c);
        if key.is_empty() {
            return;
        }
        self.want(key, c, out);
    }

    /// Asks for a message picture at viewer size (`view:<key>`, the lightbox) and returns the key.
    pub fn want_full_image(&mut self, c: &ImageContent, out: &mut Vec<MatrixCommand>) -> String {
        let key = format!("view:{}", image_key(c));
        self.want(key.clone(), c, out);
        key
    }

    fn want(&mut self, key: String, c: &ImageContent, out: &mut Vec<MatrixCommand>) {
        if self.pics.contains_key(&key) {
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
        self.avatars.insert(mxc.to_owned());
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
            // Only for a picture still held: the fetch can outlive an eviction or a released room.
            if let (Ok(Media::Bytes(b)), true) = (result, self.pics.contains_key(k)) {
                let k = k.to_owned();
                let side = side_for(&k);
                let task = pa_client_core::http::compute(move || decode_gif(&b, side));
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

    /// Uploads decoded pictures and finished GIF frames, releases what a left room showed and
    /// evicts the least recently drawn beyond the budget and the cap. Call once per frame from the
    /// draw system, before anything is drawn: `register` gives an image its egui user-texture id
    /// (`EguiContexts::add_image` with a weak handle).
    pub fn upload(&mut self, images: &mut Assets<Image>, register: impl FnMut(AssetId<Image>) -> TextureId) {
        self.upload_within(images, register, TEXTURE_BUDGET_BYTES);
    }

    fn upload_within(
        &mut self,
        images: &mut Assets<Image>,
        mut register: impl FnMut(AssetId<Image>) -> TextureId,
        budget: usize,
    ) {
        let mut gpu = |px: Pixels| {
            let bytes = px.rgba.len();
            let image = images.add(to_image(px));
            let id = register(image.id());
            Tex { _image: image, id, bytes }
        };
        let done: Vec<String> = self
            .gif_tasks
            .iter_mut()
            .filter_map(|(k, t)| pa_client_core::http::poll(t).map(|f| (k.clone(), f)))
            .map(|(k, f)| {
                if let Some(f) = f.filter(|_| self.pics.contains_key(&k)) {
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
            let px = to_pixels(&img, side_for(&k));
            drop(img);
            let size = px.size;
            let tex = gpu(px);
            self.pics.insert(
                k.clone(),
                PicState::Ready(Pic {
                    tex,
                    size,
                    frames: Vec::new(),
                    period: 0.0,
                }),
            );
            // Newer than anything drawn so far: a picture that has not been drawn yet is not the
            // one to evict.
            self.tick += 1;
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
                    .map(|(px, d)| {
                        period += d;
                        (gpu(px), d)
                    })
                    .collect();
                p.period = period;
            }
        }
        self.release_left_rooms();
        self.evict_over_budget(budget);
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
                self.drop_pic(&k);
            }
        }
        self.gif_frames.retain(|k, _| self.pics.contains_key(k));
        self.settled = self.tick;
    }

    /// Forgets a picture and everything kept for it; its textures go with the last handle.
    fn drop_pic(&mut self, key: &str) {
        self.pics.remove(key);
        self.used.remove(key);
        self.shown.remove(key);
        self.avatars.remove(key);
        self.gif_frames.remove(key);
        self.gif_tasks.remove(key);
    }

    /// Releases the pictures that only a room showed whose grace has run out.
    fn release_left_rooms(&mut self) {
        if self.leaving.is_empty() {
            return;
        }
        let due: Vec<String> = self
            .leaving
            .iter()
            .filter(|(_, t)| **t <= self.now)
            .map(|(r, _)| r.clone())
            .collect();
        for room in due {
            self.leaving.remove(&room);
            let mut orphans = Vec::new();
            for (k, rooms) in &mut self.shown {
                rooms.retain(|r| *r != room);
                if rooms.is_empty() {
                    orphans.push(k.clone());
                }
            }
            for k in orphans {
                if matches!(self.pics.get(&k), Some(PicState::Ready(_))) {
                    self.drop_pic(&k);
                } else {
                    self.shown.remove(&k);
                }
            }
        }
    }

    /// Evicts the least recently drawn pictures until the textures fit `budget`, sparing avatars
    /// and whatever was drawn since the previous upload.
    fn evict_over_budget(&mut self, budget: usize) {
        let held = |s: &Self| -> usize {
            s.pics
                .iter()
                .filter(|(k, _)| !s.avatars.contains(*k))
                .map(|(_, st)| if let PicState::Ready(p) = st { p.bytes() } else { 0 })
                .sum()
        };
        let mut total = held(self);
        if total <= budget {
            return;
        }
        let mut by_age: Vec<(u64, String, usize)> = self
            .pics
            .iter()
            .filter(|(k, _)| !self.avatars.contains(*k))
            .filter_map(|(k, st)| match st {
                PicState::Ready(p) => Some((self.used.get(k).copied().unwrap_or(0), k.clone(), p.bytes())),
                _ => None,
            })
            .filter(|(t, ..)| *t <= self.settled)
            .collect();
        by_age.sort_by_key(|(t, ..)| *t);
        for (_, k, b) in by_age {
            if total <= budget {
                break;
            }
            self.drop_pic(&k);
            total -= b;
        }
    }
}

/// The longest side a picture under `key` gets: the viewer's `view:` and `full:` pictures keep [`MAX_TEXTURE_SIDE`],
/// everything else is drawn small.
fn side_for(key: &str) -> u32 {
    if key.starts_with("full:") || key.starts_with("view:") { MAX_TEXTURE_SIDE } else { TIMELINE_SIDE }
}

fn scaled(w: u32, h: u32, max_side: u32) -> (u32, u32) {
    let side = w.max(h);
    if side <= max_side {
        return (w, h);
    }
    let f = f64::from(max_side) / f64::from(side);
    (
        ((f64::from(w) * f).round() as u32).max(1),
        ((f64::from(h) * f).round() as u32).max(1),
    )
}

/// A decoded picture scaled down to `max_side` and premultiplied.
pub fn to_pixels(img: &RgbaImage, max_side: u32) -> Pixels {
    let (w, h) = scaled(img.width, img.height, max_side);
    let mut rgba = if (w, h) == (img.width, img.height) {
        img.pixels.clone()
    } else {
        match image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(img.width, img.height, &img.pixels[..]) {
            Some(src) => image::imageops::resize(&src, w, h, image::imageops::FilterType::Triangle).into_raw(),
            None => Vec::new(),
        }
    };
    if rgba.len() != w as usize * h as usize * 4 {
        return Pixels {
            rgba: vec![0; 4],
            size: [1, 1],
        };
    }
    premultiply(&mut rgba);
    Pixels {
        rgba,
        size: [w as usize, h as usize],
    }
}

/// A decoded picture as an egui image, scaled as the viewer's texture would be (the clipboard copy).
pub fn to_color_image(img: &RgbaImage) -> egui::ColorImage {
    let px = to_pixels(img, MAX_TEXTURE_SIDE);
    egui::ColorImage::from_rgba_premultiplied(px.size, &px.rgba)
}

/// Premultiplies straight RGBA in place, byte for byte as egui's `Color32::from_rgba_unmultiplied`
/// (the managed path's conversion), which an opaque pixel passes unchanged.
fn premultiply(rgba: &mut [u8]) {
    for p in rgba.chunks_exact_mut(4) {
        if p[3] != 255 {
            p.copy_from_slice(&Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3]).to_array());
        }
    }
}

/// Pixels as a render-world-only image, sampled as egui's `TextureOptions::LINEAR`.
fn to_image(px: Pixels) -> Image {
    let mut image = Image::new(
        Extent3d {
            width: px.size[0] as u32,
            height: px.size[1] as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        px.rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..Default::default()
    });
    image
}

/// The frames of an animated GIF, each scaled to `max_side` (`None` for a still or anything
/// undecodable). Delays under 20 ms are drawn at 100 ms, as browsers do.
pub fn decode_gif(bytes: &[u8], max_side: u32) -> Option<Frames> {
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
        out.push((to_pixels(&img, max_side), secs));
    }
    (out.len() > 1).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pa_matrix::Media;

    fn decoded(store: &mut MediaStore, key: &str, side: u32) {
        let img = RgbaImage {
            width: side,
            height: side,
            pixels: vec![255; (side * side * 4) as usize],
        };
        let _ = store.on_media(key.to_owned(), Ok(Media::Image(Arc::new(img))));
    }

    fn upload(store: &mut MediaStore, images: &mut Assets<Image>, budget: usize) {
        let mut n = 0;
        store.upload_within(
            images,
            |_| {
                n += 1;
                TextureId::Managed(n)
            },
            budget,
        );
    }

    fn ready(store: &mut MediaStore, key: &str) -> bool {
        matches!(store.pic(key), Some(PicState::Ready(_)))
    }

    #[test]
    fn the_budget_evicts_the_least_recently_drawn_and_spares_the_screen() {
        let mut store = MediaStore::default();
        let mut images = Assets::<Image>::default();
        // 40 000 bytes each, 120 000 against a budget of 100 000.
        for k in ["a", "b", "c"] {
            store.pics.insert(k.to_owned(), PicState::Loading);
            decoded(&mut store, k, 100);
        }
        upload(&mut store, &mut images, 100_000);
        for k in ["a", "b", "c"] {
            assert!(matches!(store.pics.get(k), Some(PicState::Ready(_))), "{k} is new and has not been drawn: kept");
        }
        // Drawn since the last upload: b and c. a is the one that goes.
        let mut store2 = store;
        assert!(ready(&mut store2, "b"));
        assert!(ready(&mut store2, "c"));
        upload(&mut store2, &mut images, 100_000);
        assert!(!store2.pics.contains_key("a"), "least recently drawn goes first");
        assert!(ready(&mut store2, "b") && ready(&mut store2, "c"));
        assert!(store2.used.get("a").is_none() && store2.shown.get("a").is_none());
        // Everything on screen stays even over budget.
        assert!(ready(&mut store2, "b") && ready(&mut store2, "c"));
        upload(&mut store2, &mut images, 10_000);
        assert!(store2.pics.contains_key("b") && store2.pics.contains_key("c"));
        // Not drawn for a frame: now they are the oldest and go.
        upload(&mut store2, &mut images, 10_000);
        assert!(!store2.pics.contains_key("b") && !store2.pics.contains_key("c"));
    }

    #[test]
    fn avatars_are_not_counted_or_evicted_by_the_budget() {
        let mut store = MediaStore::default();
        let mut images = Assets::<Image>::default();
        let mut out = Vec::new();
        store.want_avatar("mxc://hs/av", &mut out);
        decoded(&mut store, "mxc://hs/av", 100);
        upload(&mut store, &mut images, 1);
        upload(&mut store, &mut images, 1);
        assert!(ready(&mut store, "mxc://hs/av"));
        assert!(store.shown.is_empty(), "an avatar belongs to no room");
        store.set_room(Some("r"), 0.0);
        store.set_room(None, 1.0);
        upload(&mut store, &mut images, 1);
        store.now = 100.0;
        upload(&mut store, &mut images, 1);
        assert!(ready(&mut store, "mxc://hs/av"), "leaving a room keeps its avatars");
    }

    #[test]
    fn gif_frames_of_a_dropped_picture_are_not_kept() {
        let mut store = MediaStore::default();
        let mut images = Assets::<Image>::default();
        assert!(store.on_media("gif:gone".into(), Ok(Media::Bytes(vec![1, 2, 3].into()))).is_none());
        assert!(store.gif_tasks.is_empty(), "no decode for a picture nobody holds");
        store.gif_frames.insert("gone".into(), Vec::new());
        upload(&mut store, &mut images, usize::MAX);
        assert!(store.gif_frames.is_empty());
    }

    #[test]
    fn a_left_room_releases_only_what_it_alone_showed_after_the_grace() {
        let mut store = MediaStore::default();
        let mut images = Assets::<Image>::default();
        for k in ["only-a", "both"] {
            store.pics.insert(k.to_owned(), PicState::Loading);
            decoded(&mut store, k, 8);
        }
        store.set_room(Some("A"), 0.0);
        upload(&mut store, &mut images, usize::MAX);
        assert!(ready(&mut store, "only-a") && ready(&mut store, "both"));
        store.set_room(Some("B"), 1.0);
        assert!(ready(&mut store, "both"));
        // Inside the grace nothing goes.
        store.set_room(Some("B"), 20.0);
        upload(&mut store, &mut images, usize::MAX);
        assert!(store.pics.contains_key("only-a"));
        // Past it: A's own picture goes, the shared one stays for B.
        store.set_room(Some("B"), 40.0);
        upload(&mut store, &mut images, usize::MAX);
        assert!(!store.pics.contains_key("only-a"));
        assert!(ready(&mut store, "both"));
        assert!(store.leaving.is_empty());
        // B is left in turn and the shared one goes too.
        store.set_room(None, 41.0);
        store.set_room(None, 80.0);
        upload(&mut store, &mut images, usize::MAX);
        assert!(store.pics.is_empty() && store.shown.is_empty() && store.used.is_empty());
    }

    #[test]
    fn coming_back_within_the_grace_keeps_the_pictures() {
        let mut store = MediaStore::default();
        let mut images = Assets::<Image>::default();
        store.pics.insert("p".to_owned(), PicState::Loading);
        decoded(&mut store, "p", 8);
        store.set_room(Some("A"), 0.0);
        upload(&mut store, &mut images, usize::MAX);
        assert!(ready(&mut store, "p"));
        store.set_room(Some("B"), 1.0);
        store.set_room(Some("A"), 20.0);
        store.set_room(Some("A"), 500.0);
        upload(&mut store, &mut images, usize::MAX);
        assert!(ready(&mut store, "p"));
        assert!(store.leaving.is_empty());
    }

    #[test]
    fn only_the_viewer_gets_the_big_side() {
        assert_eq!(side_for("mxc://hs/x"), TIMELINE_SIDE);
        assert_eq!(side_for("full:mxc://hs/x"), MAX_TEXTURE_SIDE);
        assert_eq!(side_for("view:mxc://hs/x"), MAX_TEXTURE_SIDE);
        let mut store = MediaStore::default();
        let mut out = Vec::new();
        let c = ImageContent {
            body: "x".into(),
            mimetype: "image/gif".into(),
            size: 0.0,
            w: None,
            h: None,
            url: Some("mxc://hs/x".into()),
            file: None,
        };
        assert_eq!(store.want_full_image(&c, &mut out), "view:mxc://hs/x");
        store.want_image(&c, &mut out);
        assert_eq!(out.len(), 4, "a picture and its frames, for each size");
    }

    #[test]
    fn scaling_keeps_aspect() {
        assert_eq!(scaled(100, 50, 2048), (100, 50));
        assert_eq!(scaled(4096, 1024, 2048), (2048, 512));
        assert_eq!(scaled(10, 40960, 2048), (1, 2048));
        assert_eq!(scaled(4032, 3024, TIMELINE_SIDE), (1024, 768));
    }

    #[test]
    fn pixels_premultiply_like_egui() {
        let img = RgbaImage {
            width: 2,
            height: 1,
            pixels: vec![10, 20, 30, 255, 200, 100, 50, 128],
        };
        let px = to_pixels(&img, MAX_TEXTURE_SIDE);
        assert_eq!(px.size, [2, 1]);
        let want: Vec<u8> = [
            Color32::from_rgba_unmultiplied(10, 20, 30, 255),
            Color32::from_rgba_unmultiplied(200, 100, 50, 128),
        ]
        .iter()
        .flat_map(|c| c.to_array())
        .collect();
        assert_eq!(px.rgba, want);
    }

    #[test]
    fn big_pictures_are_scaled_down() {
        let img = RgbaImage {
            width: 4096,
            height: 2,
            pixels: vec![255; 4096 * 2 * 4],
        };
        let px = to_pixels(&img, MAX_TEXTURE_SIDE);
        assert_eq!(px.size, [2048, 1]);
        assert_eq!(px.rgba.len(), 2048 * 4);
    }

    #[test]
    fn an_animated_gif_gives_premultiplied_frames() {
        use image::codecs::gif::GifEncoder;
        use image::{Delay, Frame};
        let mut bytes = Vec::new();
        {
            let mut enc = GifEncoder::new(&mut bytes);
            for c in [[255u8, 0, 0, 255], [0, 0, 255, 255]] {
                let buf = image::RgbaImage::from_pixel(3, 2, image::Rgba(c));
                enc.encode_frame(Frame::from_parts(buf, 0, 0, Delay::from_numer_denom_ms(50, 1))).unwrap();
            }
        }
        let frames = decode_gif(&bytes, MAX_TEXTURE_SIDE).expect("two frames");
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].0.size, [3, 2]);
        assert_eq!(frames[0].0.rgba.len(), 3 * 2 * 4);
        assert!((frames[1].1 - 0.05).abs() < 1e-9);
    }

    #[test]
    fn a_still_gif_has_no_frames() {
        // 1×1 GIF.
        let gif: &[u8] = &[
            0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 1, 0, 1, 0, 0x80, 0, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0x2c, 0, 0, 0, 0, 1,
            0, 1, 0, 0, 2, 2, 0x44, 1, 0, 0x3b,
        ];
        assert!(decode_gif(gif, MAX_TEXTURE_SIDE).is_none());
        assert!(decode_gif(b"nope", MAX_TEXTURE_SIDE).is_none());
    }
}
