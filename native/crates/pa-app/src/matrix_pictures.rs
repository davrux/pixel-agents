//! Matrix pictures as egui textures (MATRIX-44 avatars, MATRIX-46 the room picture, MATRIX-78 the
//! own picture): what the panel asks for by `mxc://` address, downloaded and decoded off the main
//! thread by the host and uploaded here, on the first frame that asks after the bytes landed.
//!
//! Asking is the request. A key is requested once; a failure is remembered (no retry per frame)
//! and shown as no picture, which the views draw as the initials tile. Thumbnails are bounded in
//! number and everything is dropped on sign-out (GPU memory is not collected).

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use egui::{Context, TextureHandle, TextureId, TextureOptions};
use pa_matrix_timeline::{FileState, MediaState, TimelineHost};
use pa_matrix_ui::PanelHost;
use pa_media::RgbaImage;

/// Thumbnails kept before the oldest-inserted half is dropped (they are downloaded again on
/// demand from the media cache's own bounded LRU).
pub const MAX_THUMBS: usize = 256;
/// The side of a requested avatar thumbnail, px (a 30-40 px tile on a 2x display).
pub const THUMB_PX: u32 = 96;
/// The largest side the GPU is asked to hold.
pub const MAX_SIDE: u32 = 8192;

/// The key of an avatar thumbnail.
pub fn thumb_key(mxc: &str) -> String {
    format!("thumb|{mxc}")
}

/// The key of an original-size picture (the lightbox).
pub fn orig_key(mxc: &str) -> String {
    format!("orig|{mxc}")
}

enum Slot {
    Loading,
    Decoded(RgbaImage),
    Ready {
        handle: TextureHandle,
        size: [u32; 2],
        id: u64,
    },
    Failed(String),
}

/// The state of one key.
#[derive(Debug, Clone, PartialEq)]
pub enum Lookup {
    /// Never requested.
    Missing,
    /// Downloading or decoding.
    Loading,
    /// A texture.
    Ready(TextureId, [u32; 2]),
    /// Failed, with the text.
    Failed(String),
}

/// The pictures of one signed-in session.
#[derive(Default)]
pub struct Pictures {
    slots: Mutex<HashMap<String, Slot>>,
    next: Mutex<u64>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Pictures {
    /// The state of `key`; the first ask of an unknown key runs `request` (once) and answers
    /// `Loading`. A decoded picture is uploaded here.
    pub fn lookup(&self, ctx: &Context, key: &str, request: impl FnOnce()) -> Lookup {
        let mut slots = lock(&self.slots);
        if !slots.contains_key(key) {
            self.evict(&mut slots);
            slots.insert(key.to_owned(), Slot::Loading);
            request();
            return Lookup::Loading;
        }
        Self::resolve(&mut slots, ctx, key, &self.next)
    }

    /// The state of `key` without requesting anything.
    pub fn peek(&self, ctx: &Context, key: &str) -> Lookup {
        let mut slots = lock(&self.slots);
        if !slots.contains_key(key) {
            return Lookup::Missing;
        }
        Self::resolve(&mut slots, ctx, key, &self.next)
    }

    fn resolve(
        slots: &mut HashMap<String, Slot>,
        ctx: &Context,
        key: &str,
        next: &Mutex<u64>,
    ) -> Lookup {
        if matches!(slots.get(key), Some(Slot::Decoded(_)))
            && let Some(Slot::Decoded(img)) = slots.remove(key)
        {
            let size = [img.width, img.height];
            let ci = egui::ColorImage::from_rgba_unmultiplied(
                [img.width as usize, img.height as usize],
                &img.pixels,
            );
            let handle = ctx.load_texture(format!("mx/{key}"), ci, TextureOptions::LINEAR);
            let mut n = lock(next);
            *n += 1;
            slots.insert(
                key.to_owned(),
                Slot::Ready {
                    handle,
                    size,
                    id: *n,
                },
            );
        }
        match slots.get(key) {
            Some(Slot::Ready { handle, size, .. }) => Lookup::Ready(handle.id(), *size),
            Some(Slot::Failed(e)) => Lookup::Failed(e.clone()),
            Some(Slot::Loading | Slot::Decoded(_)) => Lookup::Loading,
            None => Lookup::Missing,
        }
    }

    /// A download ended. A key that was dropped meanwhile (sign-out) stays dropped.
    pub fn finish(&self, key: &str, result: Result<RgbaImage, String>) {
        let mut slots = lock(&self.slots);
        let Some(slot) = slots.get_mut(key) else {
            return;
        };
        *slot = match result {
            Ok(img) if img.width == 0 || img.height == 0 => Slot::Failed("Empty picture.".into()),
            Ok(img) if img.width > MAX_SIDE || img.height > MAX_SIDE => {
                Slot::Failed("That picture is too large to display.".into())
            }
            Ok(img) => Slot::Decoded(img),
            Err(e) => Slot::Failed(e),
        };
    }

    /// Drops every original-size picture (a new one is about to be viewed).
    pub fn drop_originals(&self) {
        lock(&self.slots).retain(|k, _| !k.starts_with("orig|"));
    }

    /// Drops everything (sign-out).
    pub fn clear(&self) {
        lock(&self.slots).clear();
    }

    /// How many keys are held.
    pub fn len(&self) -> usize {
        lock(&self.slots).len()
    }

    /// Whether nothing is held.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn evict(&self, slots: &mut HashMap<String, Slot>) {
        let thumbs = slots.keys().filter(|k| k.starts_with("thumb|")).count();
        if thumbs < MAX_THUMBS {
            return;
        }
        // Oldest upload first (the texture counter), the rest of the thumbnails with it.
        let mut ready: Vec<(u64, String)> = slots
            .iter()
            .filter_map(|(k, s)| match s {
                Slot::Ready { id, .. } if k.starts_with("thumb|") => Some((*id, k.clone())),
                _ => None,
            })
            .collect();
        ready.sort_unstable();
        for (_, k) in ready.into_iter().take(thumbs / 2) {
            slots.remove(&k);
        }
    }
}

/// What the panel reads each frame: [`Pictures`] plus the way to ask for a download.
pub struct PanelPictures<'a> {
    /// The pictures.
    pub pics: &'a Pictures,
    /// The context textures are uploaded to.
    pub ctx: &'a Context,
    /// Starts a download of `(key, mxc, thumbnail side)`; `None` while there is no media cache.
    pub request: Option<&'a dyn Fn(String, String, Option<u32>)>,
}

impl PanelPictures<'_> {
    /// The avatar at `mxc` as a texture once it has landed; asking starts the download.
    pub fn avatar_texture(&self, mxc: &str) -> Option<TextureId> {
        if !mxc.starts_with("mxc://") {
            return None;
        }
        let request = self.request?;
        let key = thumb_key(mxc);
        match self.pics.lookup(self.ctx, &key, || {
            request(key.clone(), mxc.to_owned(), Some(THUMB_PX));
        }) {
            Lookup::Ready(id, _) => Some(id),
            _ => None,
        }
    }
}

/// The host the panel is drawn with: the open room's pictures and files from `media`, and every
/// avatar (rows, members, the strip) from the thumbnails.
pub struct Combined<'a> {
    /// Timeline pictures and file chips.
    pub media: &'a crate::matrix_media::MediaHost,
    /// `user id -> mxc` the open room knows for its members.
    pub senders: &'a HashMap<String, String>,
    /// Avatars.
    pub avatars: PanelPictures<'a>,
}

impl TimelineHost for Combined<'_> {
    fn picture(&self, key: &str) -> MediaState {
        self.media.picture(key)
    }
    fn file(&self, key: &str) -> FileState {
        self.media.file(key)
    }
    fn avatar(&self, _: &str, mxc: Option<&str>) -> Option<TextureId> {
        self.avatars.avatar_texture(mxc?)
    }
    fn avatar_mxc(&self, user_id: &str) -> Option<String> {
        self.senders.get(user_id).cloned()
    }
}

impl PanelHost for Combined<'_> {
    fn mxc_picture(&self, mxc: &str) -> Option<TextureId> {
        self.avatars.avatar_texture(mxc)
    }
}

/// Decodes downloaded bytes (blocking: call it on the blocking pool); [`Pictures::finish`] refuses
/// a picture whose side the GPU cannot hold.
pub fn decode_bytes(bytes: &[u8]) -> Result<RgbaImage, String> {
    pa_media::decode_picture(bytes)
        .map_err(|_| "This client can't display that picture format.".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn img(w: u32, h: u32) -> RgbaImage {
        RgbaImage {
            width: w,
            height: h,
            pixels: vec![200; (w * h * 4) as usize],
        }
    }

    #[test]
    fn asking_is_the_request_once_then_a_texture() {
        let ctx = Context::default();
        let p = Pictures::default();
        let asked = Cell::new(0);
        let k = thumb_key("mxc://h/a");
        assert_eq!(
            p.lookup(&ctx, &k, || asked.set(asked.get() + 1)),
            Lookup::Loading
        );
        assert_eq!(
            p.lookup(&ctx, &k, || asked.set(asked.get() + 1)),
            Lookup::Loading
        );
        assert_eq!(asked.get(), 1, "one download per key");
        p.finish(&k, Ok(img(4, 4)));
        assert!(matches!(
            p.lookup(&ctx, &k, || asked.set(99)),
            Lookup::Ready(_, [4, 4])
        ));
        assert_eq!(asked.get(), 1);
    }

    #[test]
    fn failure_is_remembered_not_retried() {
        let ctx = Context::default();
        let p = Pictures::default();
        let k = thumb_key("mxc://h/bad");
        let n = Cell::new(0);
        p.lookup(&ctx, &k, || n.set(n.get() + 1));
        p.finish(&k, Err("nope".into()));
        assert_eq!(
            p.lookup(&ctx, &k, || n.set(n.get() + 1)),
            Lookup::Failed("nope".into())
        );
        assert_eq!(n.get(), 1);
    }

    #[test]
    fn host_serves_avatars_and_requests_once() {
        let ctx = Context::default();
        let p = Pictures::default();
        let log = std::cell::RefCell::new(Vec::new());
        let req = |k: String, m: String, px: Option<u32>| log.borrow_mut().push((k, m, px));
        let media = crate::matrix_media::MediaHost::default();
        let senders = HashMap::from([("@a:h".to_owned(), "mxc://h/a".to_owned())]);
        let h = Combined {
            media: &media,
            senders: &senders,
            avatars: PanelPictures {
                pics: &p,
                ctx: &ctx,
                request: Some(&req),
            },
        };
        assert!(h.mxc_picture("mxc://h/a").is_none());
        assert!(h.mxc_picture("mxc://h/a").is_none());
        assert_eq!(
            log.borrow().as_slice(),
            &[(
                thumb_key("mxc://h/a"),
                "mxc://h/a".to_owned(),
                Some(THUMB_PX)
            )]
        );
        p.finish(&thumb_key("mxc://h/a"), Ok(img(2, 2)));
        assert!(h.mxc_picture("mxc://h/a").is_some());
        assert!(h.avatar("@u:h", Some("mxc://h/a")).is_some());
        assert!(h.avatar("@u:h", None).is_none());
        // Not an mxc address: nothing is requested.
        assert!(h.mxc_picture("https://evil/x.png").is_none());
        assert_eq!(log.borrow().len(), 1);
        // Whose picture stands beside a message: what the open room knows for that member.
        assert_eq!(h.avatar_mxc("@a:h").as_deref(), Some("mxc://h/a"));
        assert_eq!(h.avatar_mxc("@nobody:h"), None);
    }

    #[test]
    fn no_media_cache_means_no_request_and_no_stuck_loading() {
        let ctx = Context::default();
        let p = Pictures::default();
        let h = PanelPictures {
            pics: &p,
            ctx: &ctx,
            request: None,
        };
        assert!(h.avatar_texture("mxc://h/a").is_none());
        assert!(p.is_empty());
    }

    #[test]
    fn thumbnails_are_bounded_and_clear_drops_all() {
        let ctx = Context::default();
        let p = Pictures::default();
        for i in 0..(MAX_THUMBS + 40) {
            let k = thumb_key(&format!("mxc://h/{i}"));
            p.lookup(&ctx, &k, || {});
            p.finish(&k, Ok(img(1, 1)));
            p.peek(&ctx, &k);
        }
        assert!(p.len() <= MAX_THUMBS + 1, "held {}", p.len());
        p.clear();
        assert!(p.is_empty());
        // A download that lands after sign-out is dropped.
        p.finish("thumb|mxc://h/0", Ok(img(1, 1)));
        assert!(p.is_empty());
    }

    #[test]
    fn oversize_pictures_are_refused() {
        let ctx = Context::default();
        let p = Pictures::default();
        let k = orig_key("mxc://h/big");
        p.lookup(&ctx, &k, || {});
        p.finish(
            &k,
            Ok(RgbaImage {
                width: MAX_SIDE + 1,
                height: 1,
                pixels: Vec::new(),
            }),
        );
        assert!(matches!(p.peek(&ctx, &k), Lookup::Failed(_)));
    }
}
