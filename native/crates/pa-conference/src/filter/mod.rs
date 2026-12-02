//! Camera background filters (CONFERENCE-90..96; conference.md 2.H, 3.8, 3.9, 7.5).
//!
//! The mask comes from `pa_media::segment` (feature `bgfilter`), the compositor here is
//! `@livekit/track-processors` 0.7.2's WebGL pipeline written for the CPU ([`composite_filter`]),
//! and the generated backgrounds are `videoFilters.ts`'s canvas drawings ([`canvas`]). Every
//! failure falls back to `none` (CONFERENCE-92): a filter must never cost the camera, the audio or
//! the call.

pub mod canvas;
pub mod composite;
#[cfg(feature = "bgfilter")]
pub mod pipeline;

pub use composite::{composite_filter, cover_fit};

use pa_media::RgbaImage;

/// The seven filters of `VIDEO_FILTERS` (CONFERENCE-90), in table order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum BgFilter {
    /// No filter.
    #[default]
    None,
    /// Blur, radius 10 in MediaPipe/LiveKit units.
    Blur,
    /// Strong blur, radius 25.
    BlurStrong,
    /// Generated blue studio backdrop.
    Blue,
    /// Generated pixel-office backdrop.
    Office,
    /// Generated starfield.
    Space,
    /// The viewer's own image, cover-fitted to 1280x720.
    Custom,
}

/// The size generated and custom backgrounds are made at (`BG_W` x `BG_H`).
pub const BG_SIZE: (u32, u32) = (1280, 720);
/// Cap on a stored custom background, in characters of its JPEG data URL (`CUSTOM_MAX_CHARS`).
pub const CUSTOM_MAX_CHARS: usize = 1_400_000;

impl BgFilter {
    /// All seven, in the picker's order.
    pub const ALL: [BgFilter; 7] = [
        BgFilter::None,
        BgFilter::Blur,
        BgFilter::BlurStrong,
        BgFilter::Blue,
        BgFilter::Office,
        BgFilter::Space,
        BgFilter::Custom,
    ];

    /// The id stored under `pa-conf-filter`.
    pub fn id(self) -> &'static str {
        match self {
            BgFilter::None => "none",
            BgFilter::Blur => "blur",
            BgFilter::BlurStrong => "blur-strong",
            BgFilter::Blue => "bg-blue",
            BgFilter::Office => "bg-office",
            BgFilter::Space => "bg-space",
            BgFilter::Custom => "bg-custom",
        }
    }

    /// `filterPreset(id).id`: an unknown id is `none`.
    pub fn from_id(id: &str) -> BgFilter {
        BgFilter::ALL
            .into_iter()
            .find(|f| f.id() == id)
            .unwrap_or(BgFilter::None)
    }

    /// The caption in the picker.
    pub fn label(self) -> &'static str {
        match self {
            BgFilter::None => "No filter",
            BgFilter::Blur => "Blur",
            BgFilter::BlurStrong => "Strong blur",
            BgFilter::Blue => "Blue",
            BgFilter::Office => "Office",
            BgFilter::Space => "Space",
            BgFilter::Custom => "Your image",
        }
    }

    /// The glyph on the picker's card.
    pub fn icon(self) -> &'static str {
        match self {
            BgFilter::None => "🚫",
            BgFilter::Blur => "🌫️",
            BgFilter::BlurStrong => "💨",
            BgFilter::Blue => "🟦",
            BgFilter::Office => "🏢",
            BgFilter::Space => "🌌",
            BgFilter::Custom => "🖼️",
        }
    }

    /// The blur radius of the blur filters.
    pub fn blur_radius(self) -> Option<f32> {
        match self {
            BgFilter::Blur => Some(10.0),
            BgFilter::BlurStrong => Some(25.0),
            _ => None,
        }
    }

    /// Whether the filter keys in an image behind the person.
    pub fn is_image(self) -> bool {
        matches!(
            self,
            BgFilter::Blue | BgFilter::Office | BgFilter::Space | BgFilter::Custom
        )
    }

    /// The background image of a generated preset (1280x720); `None` for the others.
    pub fn generated_background(self) -> Option<RgbaImage> {
        match self {
            BgFilter::Blue => Some(canvas::paint_blue(BG_SIZE.0, BG_SIZE.1)),
            BgFilter::Office => Some(canvas::paint_office(BG_SIZE.0, BG_SIZE.1)),
            BgFilter::Space => Some(canvas::paint_space(BG_SIZE.0, BG_SIZE.1)),
            _ => None,
        }
    }
}

/// `savedFilter()` (CONFERENCE-91): the stored id if it names a filter, `none` otherwise, and
/// `none` for `bg-custom` while no custom image is stored.
pub fn saved_filter(stored: Option<&str>, has_custom_image: bool) -> BgFilter {
    match stored {
        Some(id) if BgFilter::ALL.iter().any(|f| f.id() == id) => {
            let f = BgFilter::from_id(id);
            if f == BgFilter::Custom && !has_custom_image {
                BgFilter::None
            } else {
                f
            }
        }
        _ => BgFilter::None,
    }
}

/// Whether a custom background is small enough to be stored (`url.length <= CUSTOM_MAX_CHARS`);
/// a larger one lives in memory for the session only.
pub fn custom_background_storable(data_url_chars: usize) -> bool {
    data_url_chars <= CUSTOM_MAX_CHARS
}

/// The reason the picker gives when filters cannot run in this build (conference.md 7.5: the
/// wording may differ from the browser's but must state the reason). `None` when they can.
pub fn unavailable_reason(segmenter_model_present: bool) -> Option<&'static str> {
    if !cfg!(feature = "bgfilter") {
        Some("This build of the app cannot run background filters.")
    } else if !segmenter_model_present {
        Some("Background filters need the segmentation model, which is missing from this install.")
    } else {
        None
    }
}

/// Text of the failure notices (CONFERENCE-96).
pub mod notice {
    /// A preset whose image cannot be produced.
    pub const IMAGE_FAILED: &str = "That background image could not be loaded.";
    /// A custom image the platform cannot decode.
    pub const CUSTOM_UNUSABLE: &str = "That image could not be used as a background.";
    /// A processor failure.
    pub fn filter_failed(message: &str) -> String {
        format!(
            "Background filter failed: {}",
            if message.is_empty() {
                "unknown error"
            } else {
                message
            }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conference_91_saved_filter_table() {
        assert_eq!(saved_filter(Some("blur"), false), BgFilter::Blur);
        assert_eq!(saved_filter(Some("bg-space"), false), BgFilter::Space);
        assert_eq!(saved_filter(Some("bg-custom"), false), BgFilter::None);
        assert_eq!(saved_filter(Some("bg-custom"), true), BgFilter::Custom);
        assert_eq!(saved_filter(Some("sepia"), true), BgFilter::None);
        assert_eq!(saved_filter(Some(""), true), BgFilter::None);
        assert_eq!(saved_filter(None, true), BgFilter::None);
    }

    #[test]
    fn conference_96_an_unknown_id_resolves_to_none() {
        assert_eq!(BgFilter::from_id("nope"), BgFilter::None);
        for f in BgFilter::ALL {
            assert_eq!(BgFilter::from_id(f.id()), f);
        }
    }

    #[test]
    fn conference_90_custom_cap() {
        assert!(custom_background_storable(1_400_000));
        assert!(!custom_background_storable(1_400_001));
    }
}
