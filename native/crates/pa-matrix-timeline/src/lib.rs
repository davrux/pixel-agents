//! The room timeline and composer views (wave 6): row kinds, scrolling and back-pagination, the
//! message menu, formatted bodies (html5ever → sanitiser → pa-text spans), pictures and files,
//! thread summaries, and the composer with markdown, mentions, the emoji picker and attachments.

pub mod actions;
pub mod attach;
pub mod composer;
mod ctx;
pub mod emoji;
mod emoji_data;
pub mod fmt;
mod intent;
pub mod items;
pub mod js;
pub mod markdown;
pub mod mentions;
pub mod paint;
pub mod picker;
pub mod richhtml;
pub mod scroll;
pub mod texts;
mod timeline;
pub mod ui_util;

pub use composer::{Composer, ReplyTarget};
pub use ctx::{FileState, MediaState, NoMedia, Reader, TimelineCtx, TimelineHost};
pub use intent::Intent;
pub use timeline::{TimelineState, TimelineView};

/// The first frame of a picture, upright, as straight RGBA (the lightbox and the clipboard).
pub fn decode_picture(bytes: &[u8]) -> Option<pa_media::RgbaImage> {
    pa_media::decode_picture(bytes).ok()
}
