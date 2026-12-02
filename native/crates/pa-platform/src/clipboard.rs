//! Clipboard through `arboard` (X11, Wayland data-control, macOS, Windows). Not exercised here: a
//! test must not overwrite the clipboard of the person running it.

use crate::{ClipAttachment, Clipboard, PlatformError, Result};

/// `arboard::Clipboard`.
pub struct SystemClipboard(arboard::Clipboard);

impl SystemClipboard {
    /// Connects to the display server's clipboard.
    pub fn new() -> Result<Self> {
        arboard::Clipboard::new()
            .map(Self)
            .map_err(|e| PlatformError::Unavailable(format!("clipboard: {e}")))
    }
}

impl Clipboard for SystemClipboard {
    fn set_text(&mut self, s: &str) -> Result<()> {
        self.0
            .set_text(s)
            .map_err(|e| PlatformError::Unavailable(format!("clipboard: {e}")))
    }

    fn get_text(&mut self) -> Result<Option<String>> {
        match self.0.get_text() {
            Ok(t) => Ok(Some(t)),
            Err(arboard::Error::ContentNotAvailable) => Ok(None),
            Err(e) => Err(PlatformError::Unavailable(format!("clipboard: {e}"))),
        }
    }

    fn get_attachment(&mut self) -> Result<Option<ClipAttachment>> {
        // Files first: a file manager that copies a picture FILE may offer its pixels as well,
        // and the file is what was meant (its name, its real bytes).
        match self.0.get().file_list() {
            Ok(files) if !files.is_empty() => return Ok(Some(ClipAttachment::Files(files))),
            _ => {}
        }
        match self.0.get_image() {
            Ok(img) if img.width > 0 && img.height > 0 => Ok(Some(ClipAttachment::Image {
                width: img.width as u32,
                height: img.height as u32,
                rgba: img.bytes.into_owned(),
            })),
            // No picture, a format this platform cannot convert, an empty one: nothing to attach.
            _ => Ok(None),
        }
    }
}
