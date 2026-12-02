//! Attachment intake (MATRIX-70, MatrixUI.ts:1769-1890,2662-2753,4060-4246): the refusals before
//! the dialog, the dialog's lines, the names of nameless clipboard files, and the dialog itself as a
//! pa-kit `PaDialog` the host opens. The bytes are never inspected here: pa-matrix-model sniffs and
//! uploads (MATRIX-71/72).

use std::sync::Arc;

use pa_kit::{ButtonKind, PaDialog, PaDialogButton};

use crate::fmt::{fmt_bytes, mime_subtype};
use crate::texts;

/// The size cap of an attachment.
pub const MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;

/// A file the user picked, pasted or dropped.
#[derive(Debug, Clone)]
pub struct PickedFile {
    /// The raw name (`""` for a nameless clipboard file).
    pub name: String,
    /// The OS-declared type (`""` when unknown).
    pub mimetype: String,
    /// The bytes.
    pub bytes: Arc<Vec<u8>>,
}

/// What the confirm dialog shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachPrompt {
    /// Identifies the pending attachment (`attachment_confirmed`).
    pub id: u64,
    /// `Send this picture?` / `Send this file?`.
    pub title: String,
    /// A picture by declared type (PNG, JPEG, GIF): the dialog previews it.
    pub is_picture: bool,
    /// The raw file name.
    pub name: String,
    /// `<size> · <SUBTYPE>` (`0 B` for an empty file; the subtype is not suppressed for
    /// `octet-stream`).
    pub size_line: String,
    /// `To <room>`.
    pub to: String,
    /// `🔒 Encrypted before it leaves this device` / `Sent unencrypted`.
    pub security: String,
    /// `Only this one of <n> files will be sent — one at a time for now.`
    pub also_picked: Option<String>,
    /// The picture's bytes for the preview.
    pub preview: Option<Arc<Vec<u8>>>,
}

/// The types that end up as a picture; used for presentation only.
pub fn is_sendable_picture(mimetype: &str) -> bool {
    matches!(mimetype, "image/png" | "image/jpeg" | "image/gif")
}

/// A nameless clipboard file gets a name whose extension matches its declared type.
pub fn name_of(f: &PickedFile) -> String {
    if !f.name.is_empty() {
        return f.name.clone();
    }
    if is_sendable_picture(&f.mimetype) {
        let ext = match f.mimetype.as_str() {
            "image/jpeg" => "jpg",
            "image/gif" => "gif",
            _ => "png",
        };
        return format!("pasted.{ext}");
    }
    "pasted-file".to_owned()
}

/// The refusals before the dialog, in order: crypto unavailable, a previous upload still running,
/// size over the cap. `Err` is the line for the status under the composer (error style).
pub fn intake(
    file: &PickedFile,
    crypto_unavailable: bool,
    uploading: bool,
) -> Result<(), &'static str> {
    if crypto_unavailable {
        return Err(texts::SENDING_UNAVAILABLE);
    }
    if uploading {
        return Err(texts::STILL_SENDING);
    }
    if file.bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(texts::FILE_TOO_BIG);
    }
    Ok(())
}

/// The dialog's content for the first of `n_files` picked files.
pub fn prompt(
    id: u64,
    file: &PickedFile,
    room_name: &str,
    encrypted: bool,
    n_files: usize,
) -> AttachPrompt {
    let is_picture = is_sendable_picture(&file.mimetype);
    let name = name_of(file);
    let size = fmt_bytes(file.bytes.len() as f64);
    let size = if size.is_empty() {
        "0 B".to_owned()
    } else {
        size
    };
    let size_line = match mime_subtype(&file.mimetype) {
        Some(sub) => format!("{size} \u{b7} {}", sub.to_uppercase()),
        None => size,
    };
    AttachPrompt {
        id,
        title: if is_picture {
            "Send this picture?"
        } else {
            "Send this file?"
        }
        .to_owned(),
        is_picture,
        name,
        size_line,
        to: format!("To {room_name}"),
        security: if encrypted {
            "\u{1f512} Encrypted before it leaves this device"
        } else {
            "Sent unencrypted"
        }
        .to_owned(),
        also_picked: (n_files > 1).then(|| {
            format!("Only this one of {n_files} files will be sent \u{2014} one at a time for now.")
        }),
        preview: is_picture.then(|| file.bytes.clone()),
    }
}

/// The `Send this file?` dialog as a pa-kit panel dialog: header `✕` (Cancel), body, `Cancel` and
/// `Send` (primary, and the default: Enter sends). `on_send` runs when Send is pressed, `on_cancel` for every other way out; both
/// should call the composer's `attachment_confirmed` / `attachment_cancelled`.
pub fn confirm_dialog(
    p: AttachPrompt,
    on_send: impl FnMut() + Send + 'static,
    on_cancel: impl FnMut() + Send + 'static,
) -> PaDialog {
    let mut texture: Option<egui::TextureHandle> = None;
    let mut tried = false;
    let title = p.title.clone();
    let mut d = PaDialog::new(title, move |ui, _out| {
        if !tried && let Some(bytes) = &p.preview {
            tried = true;
            if let Ok(img) = pa_media::decode_picture(bytes) {
                let ci = egui::ColorImage::from_rgba_unmultiplied(
                    [img.width as usize, img.height as usize],
                    &img.pixels,
                );
                texture = Some(ui.ctx().load_texture(
                    format!("mx-attach-preview-{}", p.id),
                    ci,
                    egui::TextureOptions::NEAREST,
                ));
            }
        }
        ui.horizontal_top(|ui| {
            let side = 4.0 * pa_kit::tokens::REM;
            match &texture {
                Some(t) => {
                    let s = t.size_vec2();
                    let k = (side / s.x.max(1.0)).min(side / s.y.max(1.0)).min(1.0);
                    ui.add(egui::Image::new((t.id(), s * k)));
                }
                None => {
                    let (r, _) =
                        ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::hover());
                    ui.painter().rect_filled(r, 4.0, pa_kit::tokens::DEEP_INSET);
                    pa_kit::house_label(ui, "\u{1f4ce}", 28.0, pa_kit::tokens::MUTED);
                }
            }
            ui.vertical(|ui| {
                let mut sink = Vec::new();
                pa_kit::user_text(ui, &pa_text::RichText::plain(p.name.clone()), &mut sink);
                pa_kit::house_label(ui, &p.size_line, 16.0, pa_kit::tokens::MUTED);
                pa_kit::user_text_ext(
                    ui,
                    &pa_text::RichText::plain(p.to.clone()),
                    &pa_kit::UserTextOpts {
                        size: 16.0,
                        color: pa_kit::tokens::MUTED,
                        ..pa_kit::UserTextOpts::default()
                    },
                    &mut sink,
                );
                pa_kit::house_label(ui, &p.security, 16.0, pa_kit::tokens::MUTED);
                if let Some(extra) = &p.also_picked {
                    pa_kit::house_paragraph(ui, extra, 16.0, pa_kit::tokens::WARN);
                }
            });
        });
    });
    let mut on_send = on_send;
    d.buttons.push(PaDialogButton::new(
        "Send",
        Some(ButtonKind::Primary),
        move |_| {
            on_send();
            true
        },
    ));
    // Send is the default: paste a picture, press Enter, and it is on its way. (The original's
    // dialog starts on Cancel, so the same two keys threw the picture away.)
    d.enter = Some(0);
    d.on_cancel = Some(Box::new(on_cancel));
    d
}

/// The status line under the composer while uploading: `Sending <name>…` then
/// `Sending <name>… <pct>%` (`round(loaded / total × 100)`, 0 when the total is unknown).
pub fn progress_line(name: &str, loaded: u64, total: u64) -> String {
    let pct = if total == 0 {
        0
    } else {
        ((loaded as f64 / total as f64) * 100.0).round() as u64
    };
    format!("Sending {name}\u{2026} {pct}%")
}

/// The first line of the status before any progress is known.
pub fn starting_line(name: &str) -> String {
    format!("Sending {name}\u{2026}")
}
