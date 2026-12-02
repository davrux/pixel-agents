//! Television pictures (`client/src/render/tvScreens.ts`): HTTP-26, EDITORS-67.
//!
//! The server decides WHAT each television shows (`RoomState.tvScreens`: a capability URL, a frame
//! size, delays); this fetches, decodes and keeps the picture, and says which textures to create
//! and which to free. Drawing and the frame phase belong to pa-drawlist (presentation timing,
//! invariant 2).
//!
//! * **One texture per PICTURE**, not per television and not in the atlas: a picture is a player's
//!   upload of up to 2048×288, replaced whenever somebody walks up with another, and packing it
//!   into shared pages would strand its old frames there for the life of the visit. Two televisions
//!   showing the same picture share one. It is freed the moment no television wants it
//!   ([`TvDelta::free`]), and its CPU copy is gone as soon as the caller has uploaded it.
//! * **One request per picture** however often the scene reconciles meanwhile.
//! * A television's picture is **fetched with the bearer** from the synced URL
//!   (`pa_net::routes::tv::fetch_picture`); the server serves only the CURRENT hash, so a stale URL
//!   is a 404 and a private zone's screen cannot be read by guessing a tile.
//! * A failed load is logged and leaves the television blank; the NEXT reconcile asks again (no
//!   timer, no attempt cap: HTTP-44).
//! * Sampled LINEAR, drawn "contain" on a `#050505` backing (pa-drawlist).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use pa_media::RgbaImage;
use pa_media::tv::{playback_cols, playback_frames, tv_frame_at, tv_frame_rect};
use pa_net::Http;
use pa_wire::TvScreenSync;

use crate::AssetError;
use crate::fetch::decode_art;
use crate::store::{ArtEvent, ArtNet};

/// A decoded television picture, uploaded as its own LINEAR texture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TexUpload {
    /// Capability URL (the key).
    pub src: String,
    /// The grid image: `cols × rows` frames of the picture's frame size.
    pub image: RgbaImage,
}

/// What a loaded picture is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TvPictureInfo {
    /// Frame width.
    pub frame_w: u32,
    /// Frame height.
    pub frame_h: u32,
    /// Columns of the grid, `max(1, floor(texW / frameW))`.
    pub cols: u32,
    /// Frames it can show, `max(1, min(delays, cols*rows))`: a picture is never sliced past its
    /// own edge.
    pub frames: usize,
}

/// A fetch to start, with what is needed to cut the picture once it is decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TvFetch {
    /// The capability URL.
    pub src: String,
    /// Frame width the television declares.
    pub frame_w: u32,
    /// Frame height.
    pub frame_h: u32,
    /// How many delays it declares.
    pub delays: usize,
}

/// The outcome of one reconcile.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct TvDelta {
    /// Pictures to start fetching now.
    pub fetch: Vec<TvFetch>,
    /// Decoded pictures to create textures for.
    pub uploads: Vec<TexUpload>,
    /// Pictures no television wants any more: remove their textures.
    pub free: Vec<String>,
}

/// Television pictures with per-picture lifetime.
#[derive(Debug, Default)]
pub struct TvPictures {
    pictures: HashMap<String, TvPictureInfo>,
    loading: HashMap<String, TvFetch>,
    wanted: HashSet<String>,
    ready: Vec<TexUpload>,
}

impl TvPictures {
    /// Reconciles with the synced `tvScreens`: every entry is wanted. See
    /// [`reconcile_targets`](Self::reconcile_targets).
    pub fn reconcile(&mut self, screens: &BTreeMap<String, TvScreenSync>) -> TvDelta {
        self.reconcile_targets(screens, |_| true)
    }

    /// Reconciles with the synced `tvScreens`, wanting only the entries whose television key
    /// (`"col,row"`) `is_target` accepts: a turned television shows nothing and a key with no
    /// television on the map has none to show, so neither is fetched. Cheap to call: it diffs.
    pub fn reconcile_targets(
        &mut self,
        screens: &BTreeMap<String, TvScreenSync>,
        is_target: impl Fn(&str) -> bool,
    ) -> TvDelta {
        let mut delta = TvDelta::default();
        self.wanted.clear();
        for (key, show) in screens {
            if !is_target(key) {
                continue;
            }
            if self.wanted.insert(show.src.clone())
                && !self.pictures.contains_key(&show.src)
                && !self.loading.contains_key(&show.src)
            {
                let f = TvFetch {
                    src: show.src.clone(),
                    frame_w: u32::from(show.frame_w).max(1),
                    frame_h: u32::from(show.frame_h).max(1),
                    delays: show.delays.len(),
                };
                self.loading.insert(show.src.clone(), f.clone());
                delta.fetch.push(f);
            }
        }
        let wanted = &self.wanted;
        let mut gone: Vec<String> = self
            .pictures
            .keys()
            .filter(|s| !wanted.contains(*s))
            .cloned()
            .collect();
        gone.sort();
        for s in gone {
            self.pictures.remove(&s);
            delta.free.push(s);
        }
        // A picture that arrived and is no longer wanted never gets a texture.
        self.ready.retain(|u| wanted.contains(&u.src));
        delta.uploads = std::mem::take(&mut self.ready);
        delta
    }

    /// A fetch finished. A picture nobody wants any more (the television changed while it was
    /// downloading) is dropped; otherwise it is cut into frames and queued for upload, which the
    /// next [`reconcile`](Self::reconcile) returns (the TS reconciles from the load itself).
    /// Returns whether the picture was accepted.
    pub fn deliver(&mut self, src: &str, result: Result<RgbaImage, AssetError>) -> bool {
        let Some(f) = self.loading.remove(src) else {
            return false;
        };
        let image = match result {
            Ok(i) => i,
            Err(e) => {
                tracing::warn!(target: "pa_assets", "[tv] could not load a picture: {e}");
                return false;
            }
        };
        if !self.wanted.contains(src) || self.pictures.contains_key(src) {
            return false;
        }
        let info = TvPictureInfo {
            frame_w: f.frame_w,
            frame_h: f.frame_h,
            cols: playback_cols(image.width, f.frame_w),
            frames: playback_frames(image.width, image.height, f.frame_w, f.frame_h, f.delays),
        };
        self.pictures.insert(src.to_owned(), info);
        self.ready.push(TexUpload {
            src: src.to_owned(),
            image,
        });
        true
    }

    /// What a loaded picture is made of (`None` until it has loaded).
    pub fn picture(&self, src: &str) -> Option<TvPictureInfo> {
        self.pictures.get(src).copied()
    }

    /// The frame to show `elapsed_ms` after the television first showed its picture
    /// (`TvScreenLayer.update`): `delays` is the synced list cut to the frames the picture
    /// holds, and the frame is the first whose cumulative delay exceeds `elapsed mod total`.
    /// Returns the frame index and its source rect `(x, y, w, h)` in the picture's grid, or
    /// `None` until the picture has loaded.
    pub fn frame(
        &self,
        show: &TvScreenSync,
        elapsed_ms: f64,
    ) -> Option<(usize, (u32, u32, u32, u32))> {
        let info = self.pictures.get(&show.src)?;
        let delays: Vec<u32> = show
            .delays
            .iter()
            .take(info.frames)
            .map(|d| u32::from(*d))
            .collect();
        let f = tv_frame_at(&delays, elapsed_ms);
        let (x, y) = tv_frame_rect(f, info.frame_w, info.frame_h, info.cols);
        Some((f, (x, y, info.frame_w, info.frame_h)))
    }

    /// Pictures held (decoded and wanted).
    pub fn len(&self) -> usize {
        self.pictures.len()
    }

    /// Whether none is held.
    pub fn is_empty(&self) -> bool {
        self.pictures.is_empty()
    }
}

/// "Contain": the largest size of the frame's aspect that fits the glass, as `(w, h)`
/// (`scale = min(glass.w / frameW, glass.h / frameH)`).
pub fn contain_size(glass_w: f64, glass_h: f64, frame_w: f64, frame_h: f64) -> (f64, f64) {
    let scale = (glass_w / frame_w).min(glass_h / frame_h);
    (frame_w * scale, frame_h * scale)
}

/// Fetches and decodes one picture: `GET <src>` with the bearer, then the PNG off the calling task.
pub async fn fetch_picture(http: &Http, src: &str) -> Result<RgbaImage, AssetError> {
    let bytes = pa_net::routes::tv::fetch_picture(http, src).await?;
    decode_art(bytes).await
}

/// [`TvPictures`] with its fetches: the host calls [`reconcile`](Self::reconcile) when the synced
/// `tvScreens` or the map's televisions change and whenever [`ArtEvent::TvPicture`] says a picture
/// landed; the pictures it asks for are fetched in the background.
#[derive(Clone)]
pub struct TvLayer {
    pictures: Arc<Mutex<TvPictures>>,
    net: ArtNet,
}

impl TvLayer {
    /// A layer fetching through `net` (its `notify` hears [`ArtEvent::TvPicture`]).
    pub fn new(net: ArtNet) -> Self {
        Self {
            pictures: Arc::new(Mutex::new(TvPictures::default())),
            net,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, TvPictures> {
        self.pictures
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// See [`TvPictures::reconcile_targets`]; starts the fetches it names.
    pub fn reconcile(
        &self,
        screens: &BTreeMap<String, TvScreenSync>,
        is_target: impl Fn(&str) -> bool,
    ) -> (Vec<TexUpload>, Vec<String>) {
        let delta = self.lock().reconcile_targets(screens, is_target);
        for f in delta.fetch {
            let (layer, net) = (self.clone(), self.net.clone());
            self.net.handle.spawn(async move {
                let r = fetch_picture(&net.http, &f.src).await;
                let accepted = layer.lock().deliver(&f.src, r);
                if accepted {
                    (net.notify)(ArtEvent::TvPicture);
                }
            });
        }
        (delta.uploads, delta.free)
    }

    /// See [`TvPictures::frame`].
    pub fn frame(
        &self,
        show: &TvScreenSync,
        elapsed_ms: f64,
    ) -> Option<(usize, (u32, u32, u32, u32))> {
        self.lock().frame(show, elapsed_ms)
    }

    /// See [`TvPictures::picture`].
    pub fn picture(&self, src: &str) -> Option<TvPictureInfo> {
        self.lock().picture(src)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(src: &str, w: u16, h: u16, delays: &[u16]) -> TvScreenSync {
        TvScreenSync {
            src: src.into(),
            frame_w: w,
            frame_h: h,
            delays: delays.to_vec(),
        }
    }

    fn map(items: &[(&str, TvScreenSync)]) -> BTreeMap<String, TvScreenSync> {
        items
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect()
    }

    fn img(w: u32, h: u32) -> RgbaImage {
        RgbaImage::new(w, h)
    }

    #[test]
    fn one_fetch_per_picture_however_often_it_reconciles() {
        let mut t = TvPictures::default();
        let s = map(&[("1,1", show("/tv/z/1,1/aa", 4, 2, &[100, 50]))]);
        let d = t.reconcile(&s);
        assert_eq!(d.fetch.len(), 1);
        assert!(
            t.reconcile(&s).fetch.is_empty(),
            "in flight: not asked twice"
        );
        assert!(t.reconcile(&s).fetch.is_empty());
    }

    #[test]
    fn two_televisions_showing_one_picture_share_it() {
        let mut t = TvPictures::default();
        let one = show("/tv/z/1,1/aa", 4, 2, &[100]);
        let s = map(&[("1,1", one.clone()), ("5,5", one)]);
        assert_eq!(t.reconcile(&s).fetch.len(), 1);
        assert!(t.deliver("/tv/z/1,1/aa", Ok(img(4, 2))));
        let d = t.reconcile(&s);
        assert_eq!(d.uploads.len(), 1);
        assert!(d.fetch.is_empty() && d.free.is_empty());
    }

    #[test]
    fn a_picture_is_freed_when_no_television_wants_it() {
        let mut t = TvPictures::default();
        let a = map(&[("1,1", show("/tv/z/1,1/aa", 4, 2, &[100]))]);
        t.reconcile(&a);
        t.deliver("/tv/z/1,1/aa", Ok(img(4, 2)));
        assert_eq!(t.reconcile(&a).uploads.len(), 1);
        assert!(t.picture("/tv/z/1,1/aa").is_some());
        let none = BTreeMap::new();
        let d = t.reconcile(&none);
        assert_eq!(d.free, ["/tv/z/1,1/aa"]);
        assert!(t.picture("/tv/z/1,1/aa").is_none());
        assert!(t.is_empty());
    }

    #[test]
    fn a_picture_that_changed_while_downloading_is_dropped() {
        let mut t = TvPictures::default();
        let a = map(&[("1,1", show("/tv/z/1,1/old", 4, 2, &[100]))]);
        t.reconcile(&a);
        let b = map(&[("1,1", show("/tv/z/1,1/new", 4, 2, &[100]))]);
        let d = t.reconcile(&b);
        assert_eq!(d.fetch.len(), 1, "the new picture is fetched");
        assert!(
            !t.deliver("/tv/z/1,1/old", Ok(img(4, 2))),
            "nobody wants the old one"
        );
        assert!(t.reconcile(&b).uploads.is_empty());
        assert!(t.deliver("/tv/z/1,1/new", Ok(img(4, 2))));
    }

    #[test]
    fn a_failed_load_is_asked_again_by_the_next_reconcile() {
        let mut t = TvPictures::default();
        let s = map(&[("1,1", show("/tv/z/1,1/aa", 4, 2, &[100]))]);
        assert_eq!(t.reconcile(&s).fetch.len(), 1);
        assert!(!t.deliver(
            "/tv/z/1,1/aa",
            Err(AssetError::Status {
                path: "/tv/z/1,1/aa".into(),
                status: 404
            })
        ));
        assert_eq!(
            t.reconcile(&s).fetch.len(),
            1,
            "no timer, the next reconcile retries"
        );
    }

    #[test]
    fn only_television_targets_are_fetched() {
        let mut t = TvPictures::default();
        let s = map(&[
            ("1,1", show("/tv/z/1,1/aa", 4, 2, &[100])),
            ("9,9", show("/tv/z/9,9/bb", 4, 2, &[100])),
        ]);
        let d = t.reconcile_targets(&s, |k| k == "1,1");
        assert_eq!(d.fetch.len(), 1);
        assert_eq!(d.fetch[0].src, "/tv/z/1,1/aa");
    }

    #[test]
    fn a_picture_is_never_sliced_past_its_own_edge() {
        let mut t = TvPictures::default();
        // 5 delays declared, the image holds a 2x1 grid of 4x2 frames
        let s = map(&[("1,1", show("/p", 4, 2, &[10, 20, 30, 40, 50]))]);
        t.reconcile(&s);
        t.deliver("/p", Ok(img(8, 2)));
        let info = t.picture("/p").unwrap();
        assert_eq!((info.cols, info.frames), (2, 2));
        // a picture narrower than a frame still has one column and one frame
        let mut t = TvPictures::default();
        t.reconcile(&s);
        t.deliver("/p", Ok(img(2, 1)));
        assert_eq!(
            (
                t.picture("/p").unwrap().cols,
                t.picture("/p").unwrap().frames
            ),
            (1, 1)
        );
    }

    #[test]
    fn the_frame_clock_walks_the_cumulative_delays() {
        let mut t = TvPictures::default();
        let sh = show("/p", 4, 2, &[100, 50, 2000]);
        let s = map(&[("1,1", sh.clone())]);
        t.reconcile(&s);
        // a 3x1 grid
        t.deliver("/p", Ok(img(12, 2)));
        assert!(t.frame(&show("/none", 4, 2, &[1]), 0.0).is_none());
        let at = |ms: f64| t.frame(&sh, ms).unwrap();
        assert_eq!(at(0.0), (0, (0, 0, 4, 2)));
        assert_eq!(at(99.0).0, 0);
        assert_eq!(at(100.0), (1, (4, 0, 4, 2)));
        assert_eq!(at(149.0).0, 1);
        assert_eq!(at(150.0), (2, (8, 0, 4, 2)));
        assert_eq!(at(2149.0).0, 2);
        assert_eq!(at(2150.0).0, 0, "five loops later it is the same");
        assert_eq!(at(2150.0 * 5.0 + 120.0).0, 1);
        assert_eq!(at(-5.0).0, 0);
    }

    #[test]
    fn contain_letterboxes() {
        assert_eq!(contain_size(48.0, 30.0, 128.0, 96.0), (40.0, 30.0));
        assert_eq!(contain_size(48.0, 48.0, 100.0, 100.0), (48.0, 48.0));
    }
}
