//! What the Matrix panel's rows read about downloaded media (MATRIX-74..77): the state of every
//! picture and file chip of the open room, and the textures the pictures became.
//!
//! The downloads themselves run on the runtime (`MediaCache`); their answers arrive on the main
//! thread, where a decoded picture waits as pixels until the next frame has an egui context to
//! upload it with ([`MediaHost::upload_textures`]). The maps belong to the OPEN room: they are
//! emptied when another room opens and on sign-out, so a long session does not hold a texture for
//! every picture it ever scrolled past (the bytes stay in the cache's bounded LRU).

use std::collections::HashMap;
use std::sync::Arc;

use pa_matrix_timeline::{FileState, MediaState, TimelineHost};
use pa_matrix_ui::PanelHost;

/// One picture row's lifecycle.
enum Pic {
    Loading,
    /// Downloaded and decoded; waits for a context to become a texture.
    Decoded(Arc<pa_media::RgbaImage>),
    Ready {
        texture: egui::TextureHandle,
        size: [u32; 2],
    },
    Failed(String),
}

/// The media state of the open room, and the `TimelineHost` the panel is drawn with.
#[derive(Default)]
pub struct MediaHost {
    pics: HashMap<String, Pic>,
    files: HashMap<String, FileState>,
}

impl MediaHost {
    /// Forgets everything (another room opened, or the session ended).
    pub fn reset(&mut self) {
        self.pics.clear();
        self.files.clear();
    }

    /// A picture is wanted. True when the host must start the download: it has not been asked
    /// yet, or it failed and this is the retry click (`force`).
    pub fn request_picture(&mut self, key: &str, force: bool) -> bool {
        match self.pics.get(key) {
            None => {}
            Some(Pic::Failed(_)) if force => {}
            Some(_) => return false,
        }
        self.pics.insert(key.to_owned(), Pic::Loading);
        true
    }

    /// A download ended.
    pub fn picture_done(&mut self, key: &str, r: Result<Arc<pa_media::RgbaImage>, String>) {
        let slot = match r {
            Ok(img) => Pic::Decoded(img),
            Err(e) => Pic::Failed(e),
        };
        self.pics.insert(key.to_owned(), slot);
    }

    /// A file chip was clicked. False while its download is already running.
    pub fn request_file(&mut self, key: &str) -> bool {
        if self.files.get(key) == Some(&FileState::Loading) {
            return false;
        }
        self.files.insert(key.to_owned(), FileState::Loading);
        true
    }

    /// A file download ended: the chip offers itself again, or says why it failed.
    pub fn file_done(&mut self, key: &str, err: Option<String>) {
        match err {
            None => {
                self.files.remove(key);
            }
            Some(e) => {
                self.files.insert(key.to_owned(), FileState::Failed(e));
            }
        }
    }

    /// Turns the pictures that arrived into textures. True when something changed.
    pub fn upload_textures(&mut self, ctx: &egui::Context) -> bool {
        let mut changed = false;
        for (key, slot) in &mut self.pics {
            let Pic::Decoded(img) = slot else { continue };
            let size = [img.width, img.height];
            let ci = egui::ColorImage::from_rgba_unmultiplied(
                [img.width as usize, img.height as usize],
                &img.pixels,
            );
            let texture =
                ctx.load_texture(format!("mx-pic-{key}"), ci, egui::TextureOptions::LINEAR);
            *slot = Pic::Ready { texture, size };
            changed = true;
        }
        changed
    }
}

impl TimelineHost for MediaHost {
    fn picture(&self, key: &str) -> MediaState {
        match self.pics.get(key) {
            None => MediaState::Idle,
            Some(Pic::Loading | Pic::Decoded(_)) => MediaState::Loading,
            Some(Pic::Ready { texture, size }) => MediaState::Ready {
                texture: texture.id(),
                size: *size,
            },
            Some(Pic::Failed(e)) => MediaState::Failed(e.clone()),
        }
    }
    fn file(&self, key: &str) -> FileState {
        self.files.get(key).cloned().unwrap_or(FileState::Idle)
    }
    fn avatar(&self, _: &str, _: Option<&str>) -> Option<egui::TextureId> {
        None
    }
    fn avatar_mxc(&self, _: &str) -> Option<String> {
        None
    }
}

impl PanelHost for MediaHost {
    fn mxc_picture(&self, _: &str) -> Option<egui::TextureId> {
        None
    }
}

/// The type an operating system would declare for a picked file, from its extension: the three
/// picture types the composer previews, `""` for anything else (the upload then sniffs).
pub fn declared_type_of(path: &std::path::Path) -> String {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("mp4" | "m4v") => "video/mp4",
        Some("webm") => "video/webm",
        Some("pdf") => "application/pdf",
        Some("txt") => "text/plain",
        _ => "",
    }
    .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img() -> Arc<pa_media::RgbaImage> {
        Arc::new(pa_media::RgbaImage {
            width: 2,
            height: 1,
            pixels: vec![255; 8],
        })
    }

    #[test]
    fn a_picture_is_requested_once_and_a_failure_only_retries_on_the_click() {
        let mut m = MediaHost::default();
        assert!(m.request_picture("k", false));
        assert_eq!(m.picture("k"), MediaState::Loading);
        assert!(!m.request_picture("k", false));
        m.picture_done("k", Err("boom".into()));
        assert_eq!(m.picture("k"), MediaState::Failed("boom".into()));
        assert!(!m.request_picture("k", false), "a failure does not loop");
        assert!(m.request_picture("k", true), "the click retries");
        assert_eq!(m.picture("k"), MediaState::Loading);
    }

    #[test]
    fn a_decoded_picture_becomes_a_texture_on_the_next_frame() {
        let ctx = egui::Context::default();
        let mut m = MediaHost::default();
        m.request_picture("k", false);
        m.picture_done("k", Ok(img()));
        assert_eq!(m.picture("k"), MediaState::Loading);
        assert!(m.upload_textures(&ctx));
        assert!(matches!(
            m.picture("k"),
            MediaState::Ready { size: [2, 1], .. }
        ));
        assert!(!m.upload_textures(&ctx));
        m.reset();
        assert_eq!(m.picture("k"), MediaState::Idle);
    }

    #[test]
    fn a_file_chip_downloads_once_at_a_time_and_offers_itself_again() {
        let mut m = MediaHost::default();
        assert!(m.request_file("f"));
        assert!(!m.request_file("f"));
        assert_eq!(m.file("f"), FileState::Loading);
        m.file_done("f", Some("nope".into()));
        assert_eq!(m.file("f"), FileState::Failed("nope".into()));
        assert!(m.request_file("f"));
        m.file_done("f", None);
        assert_eq!(m.file("f"), FileState::Idle);
    }

    #[test]
    fn declared_types_follow_the_extension() {
        let t = |s: &str| declared_type_of(std::path::Path::new(s));
        assert_eq!(t("a/B.PNG"), "image/png");
        assert_eq!(t("x.jpeg"), "image/jpeg");
        assert_eq!(t("x.bin"), "");
        assert_eq!(t("noext"), "");
    }
}
