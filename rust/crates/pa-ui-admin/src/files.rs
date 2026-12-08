//! Files in and out: the chooser (`<input type=file>` in the browser, the system dialog through
//! `rfd` on the desktop), a download (`<a download>` / a save dialog) and the clipboard.

use bevy::tasks::Task;

/// A file the user picked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickedFile {
    pub name: String,
    /// MIME type as the picker reported it (empty on the desktop).
    pub mime: String,
    pub bytes: Vec<u8>,
}

/// What a chooser accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accept {
    /// `image/*,.gif` (the television).
    Images,
    /// `image/png,image/*` (import frames).
    Png,
    /// `.png` plus `.json` (import a character).
    PngAndJson,
}

impl Accept {
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    fn html(self) -> &'static str {
        match self {
            Accept::Images => "image/*,.gif",
            Accept::Png => "image/png,image/*",
            Accept::PngAndJson => "image/png,.png,application/json,.json",
        }
    }

    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    fn extensions(self) -> &'static [&'static str] {
        match self {
            Accept::Images => &["png", "gif", "jpg", "jpeg", "webp", "bmp", "ico"],
            Accept::Png => &["png", "gif", "jpg", "jpeg", "webp", "bmp"],
            Accept::PngAndJson => &["png", "json"],
        }
    }
}

/// Bytes read from a picked file at most (the television's 50 MB cap, plus one to notice).
pub const MAX_READ: u64 = 50 * 1024 * 1024 + 1;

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

/// Open the chooser; resolves to the picked files (empty when cancelled).
#[cfg(not(target_arch = "wasm32"))]
pub fn pick(accept: Accept, multiple: bool) -> Task<Vec<PickedFile>> {
    // Under the comparison tool's probe the chooser is answered with the file it names (a system
    // dialog cannot be driven from a script).
    if std::env::var_os("PIXEL_RS_PROBE").is_some()
        && let Some(path) = std::env::var_os("PIXEL_RS_PROBE_PICK")
    {
        return crate::http::spawn_future(async move {
            let path = std::path::PathBuf::from(path);
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            std::fs::read(&path)
                .map(|bytes| vec![PickedFile { name, mime: String::new(), bytes }])
                .unwrap_or_default()
        });
    }
    crate::http::spawn_future(async move {
        let dialog = dialog().add_filter("Files", accept.extensions());
        let handles = if multiple {
            dialog.pick_files().await.unwrap_or_default()
        } else {
            dialog.pick_file().await.into_iter().collect()
        };
        let mut out = Vec::new();
        for h in handles {
            let path = h.path().to_path_buf();
            let name = h.file_name();
            let bytes = blocking::unblock(move || {
                use std::io::Read;
                let mut v = Vec::new();
                std::fs::File::open(&path)
                    .and_then(|f| f.take(MAX_READ).read_to_end(&mut v))
                    .map(|_| v)
            })
            .await;
            if let Ok(bytes) = bytes {
                out.push(PickedFile {
                    name,
                    mime: String::new(),
                    bytes,
                });
            }
        }
        out
    })
}

/// Open the chooser; resolves to the picked files (empty when cancelled). Called from a click,
/// so the browser's transient user activation is still live when `input.click()` runs.
#[cfg(target_arch = "wasm32")]
pub fn pick(accept: Accept, multiple: bool) -> Task<Vec<PickedFile>> {
    crate::http::spawn_future(async move { pick_web(accept, multiple).await.unwrap_or_default() })
}

#[cfg(target_arch = "wasm32")]
async fn pick_web(accept: Accept, multiple: bool) -> Option<Vec<PickedFile>> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen::prelude::Closure;
    use wasm_bindgen_futures::JsFuture;
    let doc = web_sys::window()?.document()?;
    let input: web_sys::HtmlInputElement = doc.create_element("input").ok()?.dyn_into().ok()?;
    input.set_type("file");
    input.set_accept(accept.html());
    input.set_multiple(multiple);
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
    input.click();
    let picked = JsFuture::from(chosen).await.ok()?;
    if picked != wasm_bindgen::JsValue::TRUE {
        return Some(Vec::new());
    }
    let list = input.files()?;
    let mut out = Vec::new();
    for i in 0..list.length() {
        let Some(f) = list.get(i) else { continue };
        if f.size() > MAX_READ as f64 {
            // Too big to read: hand over a marker the packer refuses by length.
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

/// Offer `bytes` as a download named `name`.
#[cfg(not(target_arch = "wasm32"))]
pub fn download(name: &str, bytes: Vec<u8>) {
    let name = name.to_owned();
    crate::http::spawn_future(async move {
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

/// Put `text` on the clipboard. Returns false where that cannot be done (the caller then shows the
/// text itself, as the TypeScript does when `navigator.clipboard` refuses).
pub fn copy_text(ctx: &bevy_egui::egui::Context, text: &str) -> bool {
    ctx.copy_text(text.to_owned());
    #[cfg(target_arch = "wasm32")]
    {
        if let Some(w) = web_sys::window() {
            let _ = w.navigator().clipboard().write_text(text);
            return true;
        }
        false
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        false
    }
}
