//! The character roster Settings offers (`characterSpritesLoaded`) and a thumbnail per skin: the
//! front standing frame, cut from the sheet the entry's `url` names (`thumbFrame`: row `down`,
//! column 1, else column 0).
//!
//! A thumbnail is fetched once per content hash (the URL carries `?v=<hash>`), decoded off the
//! frame and uploaded to egui once — nothing here is rebuilt per frame.

use std::collections::HashMap;

use bevy::asset::RenderAssetUsages;
use bevy::image::{CompressedImageFormats, ImageSampler, ImageType};
use bevy::prelude::*;
use bevy::tasks::futures_lite::future::{block_on, poll_once};
use bevy::tasks::{IoTaskPool, Task};
use pa_client_core::egui;
use pa_client_core::server_io::{ServerAccess, get};
use serde_json::Value;

/// `PLAYER_AVATAR_SKIN_PREFIX`: owned avatars are `pa:<user>` and never offered as templates.
pub const PLAYER_AVATAR_PREFIX: &str = "pa:";

#[derive(Clone, Debug, PartialEq)]
pub struct Template {
    pub id: String,
    pub name: String,
    pub url: Option<String>,
    pub frame_w: u32,
    pub frame_h: u32,
}

/// Parse `characterSpritesLoaded.characters` (`[{id, data: {name, url, artFrame: {w, h}}}]`).
pub fn parse_templates(body: &Value) -> Vec<Template> {
    let Some(list) = body.get("characters").and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|c| {
            let id = c.get("id")?.as_str()?.to_owned();
            let d = c.get("data").unwrap_or(&Value::Null);
            let dim = |k: &str, def: u32| {
                d.get("artFrame")
                    .and_then(|f| f.get(k))
                    .or_else(|| d.get("spec").and_then(|s| s.get("frame")).and_then(|f| f.get(k)))
                    .and_then(Value::as_u64)
                    .map_or(def, |v| v.clamp(1, 64) as u32)
            };
            Some(Template {
                name: d.get("name").and_then(Value::as_str).unwrap_or("").to_owned(),
                url: d
                    .get("url")
                    .and_then(Value::as_str)
                    .filter(|u| u.starts_with("/art/"))
                    .map(str::to_owned),
                frame_w: dim("w", 16),
                frame_h: dim("h", 32),
                id,
            })
        })
        .collect()
}

/// `skinLabel`: the name, or the id when there is none, disambiguated when two share a name.
pub fn skin_label(t: &Template, all: &[Template]) -> String {
    if t.name.is_empty() {
        return t.id.clone();
    }
    if all.iter().any(|o| o.id != t.id && o.name == t.name) {
        format!("{} ({})", t.name, t.id)
    } else {
        t.name.clone()
    }
}

enum Thumb {
    Loading(Task<Option<egui::ColorImage>>),
    Ready(egui::TextureHandle),
    Failed,
}

/// The roster and its thumbnails.
#[derive(Resource, Default)]
pub struct Roster {
    pub templates: Vec<Template>,
    thumbs: HashMap<String, Thumb>,
}

impl Roster {
    pub fn set(&mut self, templates: Vec<Template>) {
        // A changed URL is changed art: drop that thumbnail so it is fetched again.
        let keep: HashMap<&str, &Option<String>> = templates.iter().map(|t| (t.id.as_str(), &t.url)).collect();
        let old = std::mem::take(&mut self.templates);
        self.thumbs.retain(|id, _| {
            old.iter()
                .any(|t| &t.id == id && keep.get(id.as_str()) == Some(&&t.url))
        });
        self.templates = templates;
        // Owned avatars arrive as `playerAvatar`, not in this list; a re-sent roster must not lose them.
        for t in old.into_iter().filter(|t| t.id.starts_with(PLAYER_AVATAR_PREFIX)) {
            if !self.templates.iter().any(|o| o.id == t.id) {
                self.templates.push(t);
            }
        }
    }

    /// `playerAvatar`: an owned avatar was announced (or refreshed — a changed URL is changed art).
    pub fn upsert(&mut self, t: Template) {
        if let Some(old) = self.templates.iter_mut().find(|o| o.id == t.id) {
            if old.url != t.url {
                self.thumbs.remove(&t.id);
            }
            *old = t;
        } else {
            self.templates.push(t);
        }
    }

    /// `playerAvatarGone`.
    pub fn remove(&mut self, id: &str) {
        self.templates.retain(|t| t.id != id);
        self.thumbs.remove(id);
    }

    pub fn get(&self, id: &str) -> Option<&Template> {
        self.templates.iter().find(|t| t.id == id)
    }

    /// The templates a viewer may start from: everything but owned avatars.
    pub fn offered(&self) -> impl Iterator<Item = &Template> {
        self.templates
            .iter()
            .filter(|t| !t.id.starts_with(PLAYER_AVATAR_PREFIX))
    }

    /// The thumbnail for `id`, starting its fetch on first ask.
    pub fn thumb(&mut self, ctx: &egui::Context, access: &ServerAccess, id: &str) -> Option<egui::TextureId> {
        if !self.thumbs.contains_key(id) {
            let t = self.get(id)?;
            let Some(url) = t.url.clone() else {
                self.thumbs.insert(id.to_owned(), Thumb::Failed);
                return None;
            };
            let (w, h) = (t.frame_w, t.frame_h);
            let access = access.clone();
            let task = IoTaskPool::get().spawn(async move {
                let bytes = get(&access, &url).await.ok()?;
                front_frame(&bytes, w, h)
            });
            self.thumbs.insert(id.to_owned(), Thumb::Loading(task));
        }
        let slot = self.thumbs.get_mut(id)?;
        if let Thumb::Loading(task) = slot
            && let Some(done) = block_on(poll_once(task))
        {
            *slot = match done {
                Some(img) => {
                    Thumb::Ready(ctx.load_texture(format!("pa-thumb-{id}"), img, egui::TextureOptions::NEAREST))
                }
                None => Thumb::Failed,
            };
            ctx.request_repaint();
        }
        match slot {
            Thumb::Ready(t) => Some(t.id()),
            _ => None,
        }
    }

    /// Whether `id`'s art is there (the avatar's `Edit` / `Save as template` wait for it).
    pub fn has_art(&self, id: &str) -> bool {
        matches!(self.thumbs.get(id), Some(Thumb::Ready(_)))
    }
}

/// The uv rectangle a thumbnail is drawn with: the whole frame, nudged back by a hundredth of a source
/// pixel. A 16x32 frame at 2.5x puts a destination pixel centre exactly on a source boundary every
/// other row, and a GPU resolves that tie either way; the browser's canvas resolves it to the lower
/// source row (a negative nudge), so the two agree. Measured: preview diff 0.043 -> 0.000.
pub fn thumb_uv(frame_w: u32, frame_h: u32) -> egui::Rect {
    let (dx, dy) = (THUMB_TIE / frame_w.max(1) as f32, THUMB_TIE / frame_h.max(1) as f32);
    egui::Rect::from_min_max(egui::pos2(dx, dy), egui::pos2(1.0 + dx, 1.0 + dy))
}

const THUMB_TIE: f32 = -0.01;

/// Decode a sheet and cut the front standing frame out of it.
pub fn front_frame(png: &[u8], w: u32, h: u32) -> Option<egui::ColorImage> {
    let img = Image::from_buffer(
        png,
        ImageType::Extension("png"),
        CompressedImageFormats::NONE,
        true,
        ImageSampler::Default,
        RenderAssetUsages::MAIN_WORLD,
    )
    .ok()?;
    let (iw, ih) = (img.width(), img.height());
    let data = img.data.as_ref()?;
    if data.len() < (iw * ih * 4) as usize || ih < h {
        return None;
    }
    let col = if iw >= 2 * w { 1 } else { 0 };
    crop(data, iw, col * w, 0, w, h)
}

/// Cut an RGBA8 rectangle.
pub fn crop(rgba: &[u8], stride_px: u32, x0: u32, y0: u32, w: u32, h: u32) -> Option<egui::ColorImage> {
    if x0 + w > stride_px {
        return None;
    }
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in y0..y0 + h {
        let start = ((y * stride_px + x0) * 4) as usize;
        out.extend_from_slice(rgba.get(start..start + (w * 4) as usize)?);
    }
    Some(egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn templates_parse_and_label() {
        let b = json!({ "characters": [
            { "id": "char_0", "data": { "name": "Ada", "url": "/art/character/char_0?v=1", "artFrame": { "w": 16, "h": 32 } } },
            { "id": "char_1", "data": { "name": "Ada", "url": "https://evil/x" } },
            { "id": "pa:me", "data": { "url": "/art/character/pa%3Ame?v=2", "artFrame": { "w": 24, "h": 40 } } },
        ]});
        let t = parse_templates(&b);
        assert_eq!(t.len(), 3);
        assert_eq!(t[1].url, None, "only our own art route is fetched");
        assert_eq!((t[2].frame_w, t[2].frame_h), (24, 40));
        assert_eq!(skin_label(&t[0], &t), "Ada (char_0)");
        assert_eq!(skin_label(&t[2], &t), "pa:me");
        let mut r = Roster::default();
        r.set(t);
        assert_eq!(r.offered().count(), 2);
    }

    #[test]
    fn crop_cuts_the_right_cells() {
        // 4x2 image, pixel value = x + 10*y in the red channel.
        let mut rgba = Vec::new();
        for y in 0..2u8 {
            for x in 0..4u8 {
                rgba.extend_from_slice(&[x + 10 * y, 0, 0, 255]);
            }
        }
        let c = crop(&rgba, 4, 2, 0, 2, 2).unwrap();
        let reds: Vec<u8> = c.pixels.iter().map(|p| p.r()).collect();
        assert_eq!(reds, vec![2, 3, 12, 13]);
        assert!(
            crop(&rgba, 4, 3, 0, 2, 2).is_none(),
            "out of bounds is refused, not wrapped"
        );
    }
}
