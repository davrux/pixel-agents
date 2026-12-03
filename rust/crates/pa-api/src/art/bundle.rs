//! The merged character and pet roster — a port of the character/pet half of
//! `server/src/assets.ts`, `assetLoader.ts` and `assetOverrides.ts`, plus `art/artUrl.ts`.
//!
//! File defaults (`assets/characters/char_N.png` + optional `char_N.json`, `assets/pets/<kind>_N.png`)
//! with the stored overrides (`assets` rows of type `character` / `pet`) applied. A bundled sheet is
//! never decoded: it is the file on disk, and `/art/<kind>/<id>` serves those bytes. What a join
//! carries is the metadata plus a URL keyed by the content hash ([`with_art_url`]) — the two
//! payloads `characterSpritesLoaded` and `petSpritesLoaded`.
//!
//! The furniture catalog is NOT here: the world crate builds it from the Tiled tilesets.
//!
//! One process-wide cache, built lazily and dropped when an asset is saved or deleted
//! ([`Bundle::invalidate`]) — the merged result is identical for every zone.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};
use sha1::Digest;

use crate::app_store::{AppStore, AssetRow};
use crate::art::spec::resolve_character_spec;

pub const CHAR_FRAME: (i64, i64) = (16, 32);
pub const PET_FRAME: (i64, i64) = (16, 16);
/// `DOG_COUNT` / `CAT_COUNT` / `BIRD_COUNT`.
const PET_SLOTS: usize = 2;
pub const PET_KINDS: [&str; 3] = ["dog", "cat", "bird"];
/// `PLAYER_AVATAR_SKIN_PREFIX`: a player's own avatar is the skin `pa:<user>`.
pub const PLAYER_AVATAR_SKIN_PREFIX: &str = "pa:";
/// Editor-editable asset types (`ASSET_TYPES`).
pub const ASSET_TYPES: [&str; 2] = ["character", "pet"];

const CHAR_NAMES: [&str; 6] = ["Nora", "Ida", "Sami", "Otto", "Jonas", "Lina"];
const PET_NAMES: [(&str, &str); 6] = [
    ("dog_0", "Emma"),
    ("dog_1", "DackelPomm"),
    ("cat_0", "Loui"),
    ("cat_1", "Daisy"),
    ("bird_0", "Rudi"),
    ("bird_1", "Frieda"),
];

/// One roster entry: its JSON metadata and, when the art is an image, the sheet's bytes.
#[derive(Clone, Debug)]
pub struct ArtEntry {
    pub meta: Value,
    pub png: Option<Arc<Vec<u8>>>,
}

impl ArtEntry {
    fn from_row(row: AssetRow) -> ArtEntry {
        ArtEntry {
            meta: row.meta,
            png: row.png.map(Arc::new),
        }
    }
    fn name(&self) -> Option<&str> {
        self.meta.get("name").and_then(Value::as_str)
    }
}

/// `artHash`: the first 12 hex digits of SHA-1 over the bytes that get served. A legacy row of
/// pixel rows is hashed as the JSON of its rows and frame, as the TypeScript does. Computed, never
/// read off the entry: a stored override must not choose its own cache key.
pub fn art_hash(meta: &Value, png: Option<&[u8]>) -> String {
    let digest = match png {
        Some(b) => sha1::Sha1::digest(b),
        None => {
            let row = |k: &str| meta.get(k).cloned().unwrap_or(Value::Null).to_string();
            let frame = meta
                .get("spec")
                .and_then(|s| s.get("frame"))
                .cloned()
                .unwrap_or(Value::Null);
            let s = format!(
                "{{\"down\":{},\"up\":{},\"right\":{},\"left\":{},\"frame\":{}}}",
                row("down"),
                row("up"),
                row("right"),
                row("left"),
                frame
            );
            sha1::Sha1::digest(s.as_bytes())
        }
    };
    crate::text::hex(&digest)[..12].to_owned()
}

fn has_art(e: &ArtEntry) -> bool {
    e.png.is_some() || e.meta.get("down").is_some_and(Value::is_array)
}

/// `withArtUrl`: the entry as a join carries it — pixel rows, the sheet, `frame` and `dirs`
/// stripped, `url` and `artFrame` added (frame size from the spec, then a stored row's `frame`,
/// then the kind's default).
pub fn with_art_url(kind: &str, id: &str, e: &ArtEntry, fallback: (i64, i64)) -> Value {
    if !has_art(e) {
        return e.meta.clone();
    }
    let hash = art_hash(&e.meta, e.png.as_deref().map(Vec::as_slice));
    let url = format!(
        "/art/{kind}/{}?v={hash}",
        percent_encoding::utf8_percent_encode(id, URI_COMPONENT)
    );
    let dim = |src: Option<&Value>, k: &str| src.and_then(|f| f.get(k)).and_then(Value::as_i64);
    let spec_frame = e.meta.get("spec").and_then(|s| s.get("frame"));
    let packed = e.meta.get("frame");
    let w = dim(spec_frame, "w").or(dim(packed, "w")).unwrap_or(fallback.0);
    let h = dim(spec_frame, "h").or(dim(packed, "h")).unwrap_or(fallback.1);
    let mut m: Map<String, Value> = e.meta.as_object().cloned().unwrap_or_default();
    for k in ["down", "up", "right", "left", "png", "frame", "dirs"] {
        m.remove(k);
    }
    m.insert("url".into(), Value::String(url));
    m.insert("artFrame".into(), json!({ "w": w, "h": h }));
    Value::Object(m)
}

/// encodeURIComponent's unreserved set.
pub(crate) const URI_COMPONENT: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'!')
    .remove(b'~')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');

/// The merged roster, as built once per cache generation.
#[derive(Debug)]
pub struct Merged {
    pub characters: Vec<(String, ArtEntry)>,
    pub bundled_ids: Vec<String>,
    /// dogs, cats, birds — in `PET_KINDS` order.
    pub pets: [Vec<ArtEntry>; 3],
}

impl Merged {
    /// The `characterSpritesLoaded` message.
    pub fn character_sprites_loaded(&self) -> Value {
        json!({
            "type": "characterSpritesLoaded",
            "characters": self.characters.iter().map(|(id, e)| json!({
                "id": id, "data": with_art_url("character", id, e, CHAR_FRAME)
            })).collect::<Vec<_>>(),
            "bundledIds": self.bundled_ids,
        })
    }

    /// The `petSpritesLoaded` message.
    pub fn pet_sprites_loaded(&self) -> Value {
        let list = |k: usize| -> Vec<Value> {
            self.pets[k]
                .iter()
                .enumerate()
                .map(|(i, e)| with_art_url("pet", &format!("{}_{i}", PET_KINDS[k]), e, PET_FRAME))
                .collect()
        };
        json!({ "type": "petSpritesLoaded", "dogs": list(0), "cats": list(1), "birds": list(2) })
    }

    pub fn character(&self, id: &str) -> Option<&ArtEntry> {
        self.characters.iter().find(|(i, _)| i == id).map(|(_, e)| e)
    }

    /// A pet slot `dog_0` … `bird_1`.
    pub fn pet(&self, slot: &str) -> Option<&ArtEntry> {
        let (kind, idx) = parse_slot(slot)?;
        self.pets[kind].get(idx)
    }

    /// `petDisplayName`: a slot resolved to its name, for DISPLAY only.
    pub fn pet_display_name(&self, slot: &str) -> String {
        self.pet(slot)
            .and_then(|e| e.name().filter(|n| !n.is_empty()))
            .unwrap_or(slot)
            .to_owned()
    }
}

fn parse_slot(slot: &str) -> Option<(usize, usize)> {
    let (kind, idx) = slot.split_once('_')?;
    let k = PET_KINDS.iter().position(|p| *p == kind)?;
    if idx.is_empty() || !idx.bytes().all(|b| b.is_ascii_digit()) || idx.len() > 6 {
        return None;
    }
    Some((k, idx.parse().ok()?))
}

fn trailing_index(name: &str) -> u64 {
    name.rsplit_once('_').and_then(|(_, n)| n.parse().ok()).unwrap_or(0)
}

/// File defaults: read once, never decoded.
struct Defaults {
    characters: Vec<ArtEntry>,
    pets: [Vec<ArtEntry>; 3],
}

fn load_defaults(repo: &Path) -> Defaults {
    let char_dir = repo.join("assets/characters");
    let mut characters = Vec::new();
    // Contiguous from char_0; stop at the first gap so indices stay stable.
    for i in 0.. {
        let Ok(png) = std::fs::read(char_dir.join(format!("char_{i}.png"))) else {
            break;
        };
        let manifest = std::fs::read_to_string(char_dir.join(format!("char_{i}.json")))
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok());
        characters.push(ArtEntry {
            meta: json!({ "spec": resolve_character_spec(manifest.as_ref()) }),
            png: Some(Arc::new(png)),
        });
    }
    let pet_dir = repo.join("assets/pets");
    let pets = PET_KINDS.map(|kind| {
        (0..PET_SLOTS)
            .map_while(|i| std::fs::read(pet_dir.join(format!("{kind}_{i}.png"))).ok())
            .map(|png| ArtEntry {
                meta: json!({}),
                png: Some(Arc::new(png)),
            })
            .collect()
    });
    Defaults { characters, pets }
}

/// `withPetConfig`: a row saved before the `npc` → `petConfig` rename reads under the new name.
fn with_pet_config(mut e: ArtEntry) -> ArtEntry {
    if let Value::Object(m) = &mut e.meta
        && !m.contains_key("petConfig")
        && let Some(v) = m.remove("npc")
    {
        m.insert("petConfig".into(), v);
    }
    e
}

/// A name that merely repeats the slot id carries no information.
fn named(mut e: ArtEntry, slot: &str, fallback: String) -> ArtEntry {
    let own = e.name().map(str::to_owned);
    if own.as_deref().is_some_and(|n| !n.is_empty() && n != slot) {
        return e;
    }
    if !e.meta.is_object() {
        e.meta = json!({});
    }
    e.meta["name"] = Value::String(fallback);
    e
}

fn build(defaults: &Defaults, store: &AppStore) -> Merged {
    let mut characters: Vec<(String, ArtEntry)> = defaults
        .characters
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let id = format!("char_{i}");
            let fallback = CHAR_NAMES
                .get(i)
                .map(|s| s.to_string())
                .unwrap_or(format!("Skin {}", i + 1));
            (id.clone(), named(e.clone(), &id, fallback))
        })
        .collect();
    let bundled_ids = characters.iter().map(|(id, _)| id.clone()).collect();
    let mut rows = store.list_assets("character");
    rows.sort_by_key(|(n, _)| trailing_index(n));
    for (name, row) in rows {
        let ok = name
            .strip_prefix("char_")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        if !ok {
            continue;
        }
        let e = ArtEntry::from_row(row);
        match characters.iter_mut().find(|(id, _)| *id == name) {
            Some(slot) => slot.1 = e,
            None => characters.push((name, e)),
        }
    }
    let mut pets = defaults.pets.clone();
    let mut rows = store.list_assets("pet");
    rows.sort_by_key(|(n, _)| trailing_index(n));
    for (name, row) in rows {
        let Some((k, i)) = parse_slot(&name) else { continue };
        let e = with_pet_config(ArtEntry::from_row(row));
        let arr = &mut pets[k];
        if i < arr.len() {
            arr[i] = e;
        } else if i == arr.len() {
            arr.push(e);
        }
    }
    let pets = std::array::from_fn(|k| {
        std::mem::take(&mut pets[k])
            .into_iter()
            .enumerate()
            .map(|(i, e)| {
                let slot = format!("{}_{i}", PET_KINDS[k]);
                let kind = PET_KINDS[k];
                let fallback = PET_NAMES
                    .iter()
                    .find(|(s, _)| *s == slot)
                    .map(|(_, n)| n.to_string())
                    .unwrap_or_else(|| format!("{}{} {}", kind[..1].to_uppercase(), &kind[1..], i + 1));
                named(e, &slot, fallback)
            })
            .collect()
    });
    Merged {
        characters,
        bundled_ids,
        pets,
    }
}

/// The roster: file defaults read once, merged with the stored overrides on demand.
pub struct Bundle {
    repo: PathBuf,
    defaults: Defaults,
    store: AppStore,
    cached: Mutex<Option<Arc<Merged>>>,
}

impl Bundle {
    pub fn new(repo: &Path, store: AppStore) -> Bundle {
        let defaults = load_defaults(repo);
        tracing::info!(
            "[assets] {} character sheet(s), {} pet sheet(s), not decoded",
            defaults.characters.len(),
            defaults.pets.iter().map(Vec::len).sum::<usize>()
        );
        Bundle {
            repo: repo.to_path_buf(),
            defaults,
            store,
            cached: Mutex::new(None),
        }
    }

    pub fn repo(&self) -> &Path {
        &self.repo
    }

    /// The current merged roster. Synchronous (reads the overrides on a cache miss): call from
    /// blocking context.
    pub fn merged(&self) -> Arc<Merged> {
        let mut c = self.cached.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(m) = c.as_ref() {
            return m.clone();
        }
        let m = Arc::new(build(&self.defaults, &self.store));
        *c = Some(m.clone());
        m
    }

    /// Drop the cache so the next read re-reads the database (after a save or delete).
    pub fn invalidate(&self) {
        *self.cached.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testing::temp_db;

    fn repo() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    #[test]
    fn the_bundled_roster_travels_as_urls_with_names() {
        let (db, _d) = temp_db();
        let b = Bundle::new(&repo(), AppStore::new(db));
        let m = b.merged();
        assert!(m.characters.len() >= 6, "the repo ships char_0..");
        let msg = m.character_sprites_loaded();
        let c0 = &msg["characters"][0];
        assert_eq!(c0["id"], "char_0");
        assert_eq!(c0["data"]["name"], "Nora");
        assert!(
            c0["data"]["url"]
                .as_str()
                .unwrap()
                .starts_with("/art/character/char_0?v=")
        );
        assert_eq!(c0["data"]["artFrame"], json!({"w": 16, "h": 32}));
        assert!(c0["data"].get("png").is_none(), "a sheet must never reach a message");
        let pets = m.pet_sprites_loaded();
        assert_eq!(pets["dogs"][0]["name"], "Emma");
        assert_eq!(pets["birds"][0]["artFrame"], json!({"w": 16, "h": 16}));
        assert_eq!(m.pet_display_name("cat_1"), "Daisy");
        assert_eq!(m.pet_display_name("cat_9"), "cat_9");
    }

    #[test]
    fn an_override_replaces_its_slot_and_a_slot_name_is_not_a_name() {
        let (db, _d) = temp_db();
        let store = AppStore::new(db);
        let row = AssetRow {
            meta: json!({"name": "dog_0", "npc": {"active": true}, "frame": {"w": 16, "h": 16}, "dirs": ["down"]}),
            png: Some(vec![1, 2, 3]),
        };
        store.save_asset("pet", "dog_0", &row).unwrap();
        let b = Bundle::new(&repo(), store.clone());
        let m = b.merged();
        let e = m.pet("dog_0").unwrap();
        assert_eq!(e.meta["name"], "Emma");
        assert_eq!(e.meta["petConfig"], json!({"active": true}));
        let wire = with_art_url("pet", "dog_0", e, PET_FRAME);
        assert!(wire.get("dirs").is_none() && wire.get("frame").is_none());
        assert!(
            wire["url"]
                .as_str()
                .unwrap()
                .ends_with(&art_hash(&json!({}), Some(&[1, 2, 3])))
        );
        // Cached until invalidated.
        store.delete_asset("pet", "dog_0");
        assert!(b.merged().pet("dog_0").unwrap().png.as_deref() == Some(&vec![1, 2, 3]));
        b.invalidate();
        assert!(b.merged().pet("dog_0").unwrap().png.as_deref() != Some(&vec![1, 2, 3]));
    }
}
