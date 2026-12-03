//! Files in and out: the chooser (`<input type=file>` in the browser, the system dialog through
//! `rfd` on the desktop) and a download (`<a download>` / a save dialog). Adapted from pa-ui-admin
//! (UI areas share nothing but pa-client-core).

use bevy::tasks::Task;

/// A file the user picked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickedFile {
    /// File name.
    pub name: String,
    /// MIME type as the picker reported it (empty on the desktop).
    pub mime: String,
    /// The bytes.
    pub bytes: Vec<u8>,
}

/// Bytes read from a picked file at most (the 50 MB upload cap plus one to notice).
pub const MAX_READ: u64 = 50 * 1024 * 1024 + 1;

/// What the chooser offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accept {
    /// Anything (attachments).
    Any,
    /// `.txt,text/plain` (a key file).
    Text,
    /// PNG, JPEG or GIF (a profile picture).
    Picture,
}

/// A system file dialog over the client's window (a dialog of it, not a window of its own beside
/// it on a tiling compositor; native/ 9a3bf0bc).
#[cfg(not(target_arch = "wasm32"))]
fn dialog() -> rfd::AsyncFileDialog {
    let d = rfd::AsyncFileDialog::new();
    match pa_client_core::dialog_parent::parent() {
        Some(p) => d.set_parent(&p),
        None => d,
    }
}

/// Open the chooser; resolves to the picked file (empty when cancelled).
#[cfg(not(target_arch = "wasm32"))]
pub fn pick(accept: Accept) -> Task<Vec<PickedFile>> {
    pa_client_core::http::spawn_future(async move {
        let mut dialog = dialog();
        match accept {
            Accept::Text => dialog = dialog.add_filter("Key file", &["txt"]),
            Accept::Picture => dialog = dialog.add_filter("Picture", &["png", "jpg", "jpeg", "gif"]),
            Accept::Any => {}
        }
        let Some(h) = dialog.pick_file().await else {
            return Vec::new();
        };
        let path = h.path().to_path_buf();
        let name = h.file_name();
        match read_capped(path).await {
            Ok(bytes) => vec![PickedFile {
                name,
                mime: String::new(),
                bytes,
            }],
            Err(_) => Vec::new(),
        }
    })
}

/// Reads a file from disk (a dropped file), capped at [`MAX_READ`].
#[cfg(not(target_arch = "wasm32"))]
pub async fn read_capped(path: std::path::PathBuf) -> std::io::Result<Vec<u8>> {
    blocking::unblock(move || {
        use std::io::Read;
        let mut v = Vec::new();
        std::fs::File::open(&path)
            .and_then(|f| f.take(MAX_READ).read_to_end(&mut v))
            .map(|_| v)
    })
    .await
}

/// Open the chooser; resolves to the picked file (empty when cancelled). Called from a click, so
/// the browser's transient user activation is still live when `input.click()` runs.
#[cfg(target_arch = "wasm32")]
pub fn pick(accept: Accept) -> Task<Vec<PickedFile>> {
    let input = make_input(accept);
    pa_client_core::http::spawn_future(async move {
        match input {
            Some(i) => pick_web(i).await.unwrap_or_default(),
            None => Vec::new(),
        }
    })
}

#[cfg(target_arch = "wasm32")]
fn make_input(accept: Accept) -> Option<web_sys::HtmlInputElement> {
    use wasm_bindgen::JsCast;
    let doc = web_sys::window()?.document()?;
    let input: web_sys::HtmlInputElement = doc.create_element("input").ok()?.dyn_into().ok()?;
    input.set_type("file");
    match accept {
        Accept::Text => input.set_accept(".txt,text/plain"),
        Accept::Picture => input.set_accept("image/png,image/jpeg,image/gif"),
        Accept::Any => {}
    }
    input.click();
    Some(input)
}

#[cfg(target_arch = "wasm32")]
async fn pick_web(input: web_sys::HtmlInputElement) -> Option<Vec<PickedFile>> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen::prelude::Closure;
    use wasm_bindgen_futures::JsFuture;
    let chosen = js_sys::Promise::new(&mut |resolve, _reject| {
        let r1 = resolve.clone();
        let on_change = Closure::once_into_js(move || {
            let _ = r1.call1(&wasm_bindgen::JsValue::NULL, &wasm_bindgen::JsValue::TRUE);
        });
        let on_cancel = Closure::once_into_js(move || {
            let _ = resolve.call1(&wasm_bindgen::JsValue::NULL, &wasm_bindgen::JsValue::FALSE);
        });
        let _ = input.add_event_listener_with_callback("change", on_change.unchecked_ref());
        let _ = input.add_event_listener_with_callback("cancel", on_cancel.unchecked_ref());
    });
    let picked = JsFuture::from(chosen).await.ok()?;
    if picked != wasm_bindgen::JsValue::TRUE {
        return Some(Vec::new());
    }
    let list = input.files()?;
    let mut out = Vec::new();
    for i in 0..list.length() {
        let Some(f) = list.get(i) else { continue };
        if f.size() > MAX_READ as f64 {
            // Too big to read: a marker the size check refuses.
            out.push(PickedFile {
                name: f.name(),
                mime: f.type_(),
                bytes: vec![0; MAX_READ as usize],
            });
            continue;
        }
        let buf = JsFuture::from(f.array_buffer()).await.ok()?;
        out.push(PickedFile {
            name: f.name(),
            mime: f.type_(),
            bytes: js_sys::Uint8Array::new(&buf).to_vec(),
        });
    }
    Some(out)
}

/// What a paste can attach (native/ acfb8007): copied files, else a picture.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Clip {
    /// Copied files, in the clipboard's order.
    Files(Vec<std::path::PathBuf>),
    /// A picture as straight RGBA, `width * height * 4` bytes.
    Image { width: u32, height: u32, rgba: Vec<u8> },
}

/// The clipboard's non-text content, if any. Asked on the key press, because the answer decides
/// whether the paste is an attachment or text. Files first: a file manager that copies a picture
/// FILE may offer its pixels as well, and the file is what was meant (its name, its real bytes).
/// The X11 clipboard (arboard; the client runs through XWayland, whose clipboard is the session's).
#[cfg(not(target_arch = "wasm32"))]
pub fn clipboard_attachment() -> Option<Clip> {
    let mut cb = arboard::Clipboard::new().ok()?;
    if let Ok(files) = cb.get().file_list()
        && !files.is_empty()
    {
        return Some(Clip::Files(files));
    }
    let img = cb.get_image().ok()?;
    (img.width > 0 && img.height > 0).then(|| Clip::Image {
        width: img.width as u32,
        height: img.height as u32,
        rgba: img.bytes.into_owned(),
    })
}

/// What a pasted clipboard content becomes, off the frame (PNG encoding, a file read). A picture
/// is sent as `pasted.png`. Of several copied files the first is read; the rest only count, for the
/// dialog's "only this one of N" note. Empty when nothing could be read.
#[cfg(not(target_arch = "wasm32"))]
pub fn pasted(clip: Clip) -> Task<Vec<PickedFile>> {
    pa_client_core::http::spawn_future(async move {
        match clip {
            Clip::Image { width, height, rgba } => {
                blocking::unblock(move || match encode_png(width, height, &rgba) {
                    Some(bytes) => vec![PickedFile {
                        name: PASTED_PICTURE.to_owned(),
                        mime: "image/png".to_owned(),
                        bytes,
                    }],
                    None => Vec::new(),
                })
                .await
            }
            Clip::Files(paths) => {
                let Some(first) = paths.first().cloned() else {
                    return Vec::new();
                };
                let name = first
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let Ok(bytes) = read_capped(first).await else {
                    return Vec::new();
                };
                let mut out = vec![PickedFile {
                    name,
                    mime: String::new(),
                    bytes,
                }];
                // The others only count (`picked`); their bytes are never read.
                out.extend((1..paths.len()).map(|_| PickedFile {
                    name: String::new(),
                    mime: String::new(),
                    bytes: Vec::new(),
                }));
                out
            }
        }
    })
}

/// The name a pasted picture is sent under.
pub const PASTED_PICTURE: &str = "pasted.png";

/// RGBA pixels as a PNG; `None` when the buffer does not match the size.
#[cfg(not(target_arch = "wasm32"))]
pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    use image::ImageEncoder;
    if rgba.len() as u64 != u64::from(width) * u64::from(height) * 4 {
        return None;
    }
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(rgba, width, height, image::ExtendedColorType::Rgba8)
        .ok()?;
    Some(out)
}

/// Offer `bytes` as a download named `name`.
#[cfg(not(target_arch = "wasm32"))]
pub fn download(name: &str, bytes: Vec<u8>) {
    let name = name.to_owned();
    pa_client_core::http::spawn_future(async move {
        if let Some(h) = dialog().set_file_name(&name).save_file().await {
            let _ = h.write(&bytes).await;
        }
    })
    .detach();
}

/// Offer `bytes` as a download named `name` (`<a download>` on a blob URL, revoked at once).
#[cfg(target_arch = "wasm32")]
pub fn download(name: &str, bytes: Vec<u8>) {
    use wasm_bindgen::JsCast;
    let run = || -> Option<()> {
        let doc = web_sys::window()?.document()?;
        let arr = js_sys::Array::new();
        arr.push(&js_sys::Uint8Array::from(&bytes[..]));
        let blob = web_sys::Blob::new_with_u8_array_sequence(&arr).ok()?;
        let url = web_sys::Url::create_object_url_with_blob(&blob).ok()?;
        let a: web_sys::HtmlAnchorElement = doc.create_element("a").ok()?.dyn_into().ok()?;
        a.set_href(&url);
        a.set_download(name);
        a.click();
        let _ = web_sys::Url::revoke_object_url(&url);
        Some(())
    };
    let _ = run();
}

/// Put `text` on the clipboard (egui's clipboard, plus the browser's async API).
pub fn copy_text(ctx: &bevy_egui::egui::Context, text: &str) {
    ctx.copy_text(text.to_owned());
    #[cfg(target_arch = "wasm32")]
    if let Some(w) = web_sys::window() {
        let _ = w.navigator().clipboard().write_text(text);
    }
}
