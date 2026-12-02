//! The filter on the published camera track (feature `bgfilter`): person mask from
//! `pa_media::segment`, composited by [`super::composite`] (CONFERENCE-90..94).
//!
//! The pipeline runs on the camera pump's thread, one frame at a time, so "filter apply/attach
//! calls are serialised" (CONFERENCE-94) holds by construction. Every failure, whether the model
//! does not load, the segmenter errors, or an image background cannot be produced, ends in
//! `none` and a notice (CONFERENCE-92, 96): the frame goes on unfiltered, nothing else notices.

use std::sync::Arc;

use pa_media::RgbaImage;
use pa_media::segment::SelfieSegmenter;

use super::composite::{Compositor, cover_fit};
use super::{BG_SIZE, BgFilter, notice};

/// A filter pipeline for one call.
pub struct FilterPipeline {
    model: Option<Arc<[u8]>>,
    segmenter: Option<SelfieSegmenter>,
    compositor: Compositor,
    filter: BgFilter,
    background: Option<RgbaImage>,
    custom: Option<RgbaImage>,
    mask: Option<Vec<f32>>,
    /// The segmenter runs on every n-th frame and the mask is reused between (1 = every frame).
    mask_every: u32,
    since_mask: u32,
}

impl FilterPipeline {
    /// A pipeline over the segmenter model bytes (`selfie_segmenter.tflite`); `None` means every
    /// filter other than `none` fails with a notice.
    pub fn new(model: Option<Arc<[u8]>>) -> Self {
        Self {
            model,
            segmenter: None,
            compositor: Compositor::new(),
            filter: BgFilter::None,
            background: None,
            custom: None,
            mask: None,
            mask_every: 1,
            since_mask: 0,
        }
    }

    /// The segmenter's cadence: the mask of one frame serves the next `n - 1`.
    pub fn set_mask_every(&mut self, n: u32) {
        self.mask_every = n.max(1);
    }

    /// The filter in force.
    pub fn filter(&self) -> BgFilter {
        self.filter
    }

    /// Stores the custom background (already the viewer's image; it is cover-fitted here).
    pub fn set_custom_background(&mut self, image: Option<RgbaImage>) {
        self.custom = image.map(|i| {
            if (i.width, i.height) == BG_SIZE {
                i
            } else {
                cover_fit(&i, BG_SIZE.0, BG_SIZE.1)
            }
        });
        if self.filter == BgFilter::Custom {
            self.background = self.custom.clone();
        }
    }

    /// Selects a filter. `Err` carries the notice and the filter is `none` afterwards; `Ok` is the
    /// filter in force (what was asked).
    pub fn select(&mut self, want: BgFilter) -> Result<BgFilter, String> {
        self.filter = BgFilter::None;
        self.background = None;
        if want == BgFilter::None {
            return Ok(BgFilter::None);
        }
        if want.is_image() {
            let bg = match want {
                BgFilter::Custom => self.custom.clone(),
                other => other.generated_background(),
            };
            let Some(bg) = bg else {
                return Err(if want == BgFilter::Custom {
                    notice::CUSTOM_UNUSABLE.to_owned()
                } else {
                    notice::IMAGE_FAILED.to_owned()
                });
            };
            self.background = Some(bg);
        }
        self.ensure_segmenter()?;
        self.filter = want;
        self.mask = None;
        self.since_mask = self.mask_every;
        Ok(want)
    }

    fn ensure_segmenter(&mut self) -> Result<(), String> {
        if self.segmenter.is_some() {
            return Ok(());
        }
        let Some(model) = self.model.as_deref() else {
            return Err(notice::filter_failed("the segmentation model is missing"));
        };
        match SelfieSegmenter::load(model) {
            Ok(s) => {
                self.segmenter = Some(s);
                Ok(())
            }
            Err(e) => Err(notice::filter_failed(&e.to_string())),
        }
    }

    /// Filters one camera frame in place. `Err` is the notice of a failure; the filter is `none`
    /// from then on and the frame was left as it was.
    pub fn process(&mut self, frame: &mut RgbaImage) -> Result<(), String> {
        if self.filter == BgFilter::None {
            return Ok(());
        }
        if self.since_mask >= self.mask_every || self.mask.is_none() {
            let Some(seg) = self.segmenter.as_mut() else {
                self.filter = BgFilter::None;
                return Err(notice::filter_failed("no segmenter"));
            };
            match seg.mask(frame) {
                Ok(m) => self.mask = Some(m.0),
                Err(e) => {
                    self.filter = BgFilter::None;
                    self.background = None;
                    return Err(notice::filter_failed(&e.to_string()));
                }
            }
            self.since_mask = 0;
        }
        self.since_mask += 1;
        self.compositor.composite(
            frame,
            self.mask.as_deref(),
            &self.filter,
            self.background.as_ref(),
        );
        Ok(())
    }

    /// Frees the segmenter and the images (teardown, CONFERENCE-49).
    pub fn destroy(&mut self) {
        self.segmenter = None;
        self.background = None;
        self.mask = None;
        self.filter = BgFilter::None;
    }
}
