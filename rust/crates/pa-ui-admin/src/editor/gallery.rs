//! The character, pet and avatar templates as the editor, the Assets panel and the avatar block
//! see them: the metadata from `characterSpritesLoaded`, `petSpritesLoaded`, `playerAvatar` and
//! `playerAvatarGone` (EDITORS-52), and the sheets' PIXELS, fetched from `/art/<kind>/<id>?v=`
//! on first use and kept per URL (the URL carries the content hash, so a re-save is a new URL).
//!
//! The world renderer draws from its own atlas; only the surfaces that edit or thumbnail pixels
//! need them, so nothing here is fetched until one of those asks.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bevy::prelude::*;
use bevy::tasks::Task;
use pa_client_core::net::ServerMsg;
use pa_client_core::server_io::{ServerAccess, get};
use serde_json::Value;

use super::model::{Template, sheet_template};
use super::sprite::Frame;
use crate::media::{RgbaImage, decode_png};
use crate::shared::resolve_character_spec;

/// `PLAYER_AVATAR_SKIN_PREFIX`.
pub const AVATAR_PREFIX: &str = "pa:";

/// One template's metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: String,
    pub name: Option<String>,
    pub spec: Option<Value>,
    pub pet_config: Option<Value>,
    /// `/art/<kind>/<id>?v=<hash>`; `None` = no art.
    pub url: Option<String>,
    /// `artFrame ?? spec.frame`, default 16×32.
    pub frame: (u32, u32),
}

impl Entry {
    fn from_data(id: &str, data: &Value) -> Entry {
        let dim = |v: Option<&Value>, k: &str| v.and_then(|f| f.get(k)).and_then(Value::as_u64).map(|n| n as u32);
        let art = data.get("artFrame");
        let spec_frame = data.get("spec").and_then(|s| s.get("frame"));
        Entry {
            id: id.to_owned(),
            name: data.get("name").and_then(Value::as_str).map(str::to_owned),
            spec: data.get("spec").cloned().filter(|v| v.is_object()),
            pet_config: data.get("petConfig").cloned().filter(|v| v.is_object()),
            url: data.get("url").and_then(Value::as_str).map(str::to_owned),
            frame: (
                dim(art, "w").or(dim(spec_frame, "w")).unwrap_or(16).clamp(1, 64),
                dim(art, "h").or(dim(spec_frame, "h")).unwrap_or(32).clamp(1, 64),
            ),
        }
    }
}

enum Sheet {
    Loading(Task<Option<RgbaImage>>),
    Ready(Arc<RgbaImage>),
    Failed,
}

/// Every template the client knows, plus the pixels fetched so far.
#[derive(Resource, Default)]
pub struct Gallery {
    pub characters: Vec<Entry>,
    pub bundled: HashSet<String>,
    /// `dog_0`, `cat_1`, … in message order.
    pub pets: Vec<Entry>,
    /// `pa:<user>` avatars seen.
    pub avatars: HashMap<String, Entry>,
    sheets: HashMap<String, Sheet>,
    /// Bumped whenever a list or a sheet changes.
    pub generation: u64,
}

impl Gallery {
    /// Every template id (characters, pets, avatars).
    pub fn entry(&self, id: &str) -> Option<&Entry> {
        self.characters
            .iter()
            .chain(self.pets.iter())
            .find(|e| e.id == id)
            .or_else(|| self.avatars.get(id))
    }

    /// Gallery skins (no `pa:` ids).
    pub fn gallery(&self) -> impl Iterator<Item = &Entry> {
        self.characters.iter().filter(|e| !e.id.starts_with(AVATAR_PREFIX))
    }

    /// Whether the art of `id` is known to exist (it has a URL).
    pub fn has_art(&self, id: &str) -> bool {
        self.entry(id).is_some_and(|e| e.url.is_some())
    }

    /// The decoded sheet of `id`, starting its download if needed. `None` while loading or when
    /// there is no art.
    pub fn sheet(&mut self, access: &ServerAccess, id: &str) -> Option<Arc<RgbaImage>> {
        let url = self.entry(id)?.url.clone()?;
        match self.sheets.get(&url) {
            Some(Sheet::Ready(img)) => Some(img.clone()),
            Some(_) => None,
            None => {
                let access = access.clone();
                let u = url.clone();
                let task = crate::http::spawn_future(async move {
                    let bytes = get(&access, &u).await.ok()?;
                    decode_png(&bytes).ok()
                });
                self.sheets.insert(url, Sheet::Loading(task));
                None
            }
        }
    }

    /// Whether the sheet of `id` is still downloading.
    pub fn loading(&self, id: &str) -> bool {
        self.entry(id)
            .and_then(|e| e.url.as_ref())
            .is_some_and(|u| matches!(self.sheets.get(u), Some(Sheet::Loading(_))))
    }

    /// The template with its pixels (all four rows; a three-row sheet mirrors right into left).
    pub fn template(&mut self, access: &ServerAccess, id: &str) -> Option<Template> {
        let img = self.sheet(access, id)?;
        let e = self.entry(id)?.clone();
        let mut work = sheet_template(&img, e.frame.0, e.frame.1);
        if img.height / e.frame.1.max(1) < 4 {
            // A three-row file: the editor seeds left from a mirrored right only when it is edited.
            work.left = None;
        }
        Some(Template {
            id: e.id.clone(),
            name: e.name.clone(),
            spec: e.spec.as_ref().map(|s| resolve_character_spec(Some(s))),
            pet_config: e.pet_config.clone(),
            work,
        })
    }

    /// The front standing frame (`down[1] ?? down[0]`) for a thumbnail.
    pub fn thumbnail(&mut self, access: &ServerAccess, id: &str) -> Option<Frame> {
        let img = self.sheet(access, id)?;
        let (fw, fh) = self.entry(id)?.frame;
        let cols = (img.width / fw.max(1)).max(1);
        let col = if cols > 1 { 1 } else { 0 };
        Some(Frame::from_image(
            &img,
            (col * fw) as usize,
            0,
            fw as usize,
            fh as usize,
        ))
    }

    fn poll(&mut self) {
        let mut changed = false;
        for sheet in self.sheets.values_mut() {
            if let Sheet::Loading(task) = sheet
                && let Some(res) = crate::http::poll(task)
            {
                *sheet = match res {
                    Some(img) => Sheet::Ready(Arc::new(img)),
                    None => Sheet::Failed,
                };
                changed = true;
            }
        }
        if changed {
            self.generation += 1;
        }
    }

    /// Drop pixels no template points at any more (a replaced sheet's old URL).
    fn prune(&mut self) {
        let live: HashSet<String> = self
            .characters
            .iter()
            .chain(self.pets.iter())
            .chain(self.avatars.values())
            .filter_map(|e| e.url.clone())
            .collect();
        self.sheets.retain(|u, _| live.contains(u));
    }

    /// Apply one server message; true when it was one of ours.
    pub fn apply(&mut self, msg: &ServerMsg) -> bool {
        match msg.ty.as_str() {
            "characterSpritesLoaded" => {
                self.characters = msg
                    .body
                    .get("characters")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|c| {
                                let id = c.get("id")?.as_str()?;
                                Some(Entry::from_data(id, c.get("data").unwrap_or(&Value::Null)))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                self.bundled = msg
                    .body
                    .get("bundledIds")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
                    .unwrap_or_default();
            }
            "petSpritesLoaded" => {
                let mut pets = Vec::new();
                for (key, kind) in [("dogs", "dog"), ("cats", "cat"), ("birds", "bird")] {
                    if let Some(list) = msg.body.get(key).and_then(Value::as_array) {
                        for (i, d) in list.iter().enumerate() {
                            let mut e = Entry::from_data(&format!("{kind}_{i}"), d);
                            if d.get("artFrame").is_none() && d.get("spec").and_then(|s| s.get("frame")).is_none() {
                                e.frame = (16, 16);
                            }
                            pets.push(e);
                        }
                    }
                }
                self.pets = pets;
            }
            "playerAvatar" => {
                let id = msg.str("id");
                if !id.starts_with(AVATAR_PREFIX) {
                    return true;
                }
                self.avatars.insert(id.to_owned(), Entry::from_data(id, &msg.body));
            }
            "playerAvatarGone" => {
                self.avatars.remove(msg.str("id"));
            }
            _ => return false,
        }
        self.prune();
        self.generation += 1;
        true
    }
}

/// Keep the gallery in step with the server.
pub fn sync_gallery(mut msgs: MessageReader<ServerMsg>, mut gallery: ResMut<Gallery>) {
    for m in msgs.read() {
        gallery.apply(m);
    }
    gallery.poll();
}

/// `newId` of the avatar category and the Assets panel's `Copy`: the smallest free `char_<n>`.
pub fn next_char_id(gallery: &Gallery) -> String {
    let ids: Vec<String> = gallery.characters.iter().map(|e| e.id.clone()).collect();
    super::model::new_char_id(&ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_fill_the_lists() {
        let mut g = Gallery::default();
        g.apply(&ServerMsg {
            ty: "characterSpritesLoaded".into(),
            body: serde_json::json!({"characters": [
                {"id": "char_0", "data": {"name": "Ann", "url": "/art/character/char_0?v=1", "artFrame": {"w": 16, "h": 32}}},
                {"id": "char_2", "data": {"name": "Bo", "spec": {"frame": {"w": 32, "h": 32}, "tracks": []}}}
            ], "bundledIds": ["char_0"]}),
        });
        assert_eq!(g.characters.len(), 2);
        assert!(g.bundled.contains("char_0"));
        assert!(g.has_art("char_0") && !g.has_art("char_2"));
        assert_eq!(g.entry("char_2").unwrap().frame, (32, 32));
        assert_eq!(next_char_id(&g), "char_1");
        g.apply(&ServerMsg {
            ty: "petSpritesLoaded".into(),
            body: serde_json::json!({"dogs": [{"name": "Rex"}], "cats": [], "birds": [{}]}),
        });
        assert_eq!(
            g.pets.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            vec!["dog_0", "bird_0"]
        );
        assert_eq!(g.entry("dog_0").unwrap().frame, (16, 16));
        g.apply(&ServerMsg {
            ty: "playerAvatar".into(),
            body: serde_json::json!({"id": "pa:ann", "name": "Avatar", "url": "/art/character/pa%3Aann?v=2"}),
        });
        assert!(g.has_art("pa:ann"));
        g.apply(&ServerMsg {
            ty: "playerAvatarGone".into(),
            body: serde_json::json!({"id": "pa:ann"}),
        });
        assert!(g.entry("pa:ann").is_none());
    }
}
