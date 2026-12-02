//! Skin and pet template store (SHAREDLOGIC-27). TS: `sprites/spriteData.ts`, fed by
//! `net/bridge.ts`.
//!
//! The TS keeps this as module state; here it is a value the scene owns. `data` is METADATA only
//! on the client: art is a PNG sheet, so the pixel rows are absent, and two answers follow:
//! [`TemplateStore::character_size`] is always 16x32 unless a legacy entry carried rows, while the
//! renderer uses the real sheet frame (`sheetFrameSize`). A port must keep both or the tooltip
//! offset and the chat-bubble anchor differ from the original for 64-tall characters.
//!
//! The wire `spec` is used RAW and never normalised through `resolveCharacterSpec`.

use serde_json::Value;

use crate::enums::PetKind;
use crate::pose;
use crate::spec::{
    CharacterSpec, DEFAULT_PET_CONFIG, PetConfig, default_character_spec, pet_sprite_spec,
    resolve_pet_config,
};

/// `PALETTE_COUNT`: the character count assumed before the first `characterSpritesLoaded`.
pub const PALETTE_COUNT: usize = 6;

/// `LoadedCharacterData` as the client holds it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TemplateData {
    /// Display name (a server-written string).
    pub name: Option<String>,
    /// The spec as sent, RAW; `None` when absent or malformed (then the default applies).
    pub spec: Option<CharacterSpec>,
    /// The pet config as sent, resolved on use.
    pub pet_config: Option<Value>,
    /// `/art/<kind>/<id>?v=<hash>`; absent means no sheet.
    pub url: Option<String>,
    /// `artFrame`, sent by the server for every entry.
    pub art_frame: Option<(u32, u32)>,
    /// Frame size of a LEGACY entry that carried pixel rows (`down[0]`), the only case where
    /// the real size is known to the store.
    pub legacy_frame: Option<(u32, u32)>,
}

impl TemplateData {
    /// Reads one wire entry (`characterSpritesLoaded.characters[].data`, a `petSpritesLoaded`
    /// element, or a `playerAvatar` payload).
    pub fn from_wire(v: &Value) -> TemplateData {
        let dim = |x: &Value| {
            x.as_f64()
                .filter(|n| n.is_finite() && *n >= 0.0)
                .map(|n| n as u32)
        };
        let art_frame = v
            .get("artFrame")
            .and_then(|f| Some((dim(f.get("w")?)?, dim(f.get("h")?)?)));
        // `down[0]` is the first frame, rows of cells: {w: f[0].length ?? 16, h: f.length}.
        let legacy_frame = v
            .get("down")
            .and_then(Value::as_array)
            .and_then(|d| d.first())
            .and_then(Value::as_array)
            .filter(|f| !f.is_empty())
            .map(|f| {
                let w = f[0].as_array().map_or(16, |r| r.len() as u32);
                (w, f.len() as u32)
            });
        TemplateData {
            name: v.get("name").and_then(Value::as_str).map(str::to_owned),
            spec: v.get("spec").and_then(CharacterSpec::from_wire),
            pet_config: v.get("petConfig").filter(|c| !c.is_null()).cloned(),
            url: v.get("url").and_then(Value::as_str).map(str::to_owned),
            art_frame,
            legacy_frame,
        }
    }

    /// `withSheet`'s frame size: `entry.artFrame ?? entry.spec?.frame ?? {16, 32}`.
    pub fn sheet_frame(&self) -> (u32, u32) {
        self.art_frame
            .or_else(|| self.spec.as_ref().map(|s| (s.frame_w, s.frame_h)))
            .unwrap_or((16, 32))
    }
}

/// A flat pet roster row (`getPetRoster`).
#[derive(Debug, Clone, PartialEq)]
pub struct PetRosterEntry {
    /// Species.
    pub kind: PetKind,
    /// Index within the species.
    pub variant: usize,
    /// Its template.
    pub data: TemplateData,
}

/// The store.
#[derive(Debug, Clone, Default)]
pub struct TemplateStore {
    characters: Option<Vec<(String, TemplateData)>>,
    dogs: Vec<TemplateData>,
    cats: Vec<TemplateData>,
    birds: Vec<TemplateData>,
}

impl TemplateStore {
    /// An empty store (before any message).
    pub fn new() -> TemplateStore {
        TemplateStore::default()
    }

    /// `setCharacterTemplates(list)`.
    pub fn set_character_templates(&mut self, list: Vec<(String, TemplateData)>) {
        self.characters = Some(list);
    }

    /// `getCharacterTemplates()`: `None` before the first `characterSpritesLoaded`.
    pub fn character_templates(&self) -> Option<&[(String, TemplateData)]> {
        self.characters.as_deref()
    }

    /// `upsertCharacterTemplate(id, data)`: replaces the entry with that id in place, else
    /// APPENDS. A store that was never loaded starts a list.
    pub fn upsert_character_template(&mut self, id: &str, data: TemplateData) {
        let list = self.characters.get_or_insert_with(Vec::new);
        match list.iter_mut().find(|(i, _)| i == id) {
            Some(slot) => slot.1 = data,
            None => list.push((id.to_owned(), data)),
        }
    }

    /// `removeCharacterTemplate(id)`: a missing id is a no-op.
    pub fn remove_character_template(&mut self, id: &str) {
        if let Some(list) = self.characters.as_mut() {
            list.retain(|(i, _)| i != id);
        }
    }

    fn character(&self, id: &str) -> Option<&TemplateData> {
        self.characters
            .as_ref()?
            .iter()
            .find(|(i, _)| i == id)
            .map(|(_, d)| d)
    }

    /// `firstSkinId()`: the first loaded id, else `char_0`.
    pub fn first_skin_id(&self) -> &str {
        self.characters
            .as_ref()
            .and_then(|l| l.first())
            .map_or("char_0", |(id, _)| id.as_str())
    }

    /// `getSkinIds()`: ids in list order, `[]` before the first load.
    pub fn skin_ids(&self) -> Vec<&str> {
        self.characters
            .as_ref()
            .map_or_else(Vec::new, |l| l.iter().map(|(i, _)| i.as_str()).collect())
    }

    /// `getLoadedCharacterCount()`: the list length, or [`PALETTE_COUNT`] before the first load.
    pub fn loaded_character_count(&self) -> usize {
        self.characters.as_ref().map_or(PALETTE_COUNT, Vec::len)
    }

    /// `getSkinSpec(skin)`: the entry's spec, else the default. NO fallback to the first skin.
    pub fn skin_spec(&self, skin: &str) -> &CharacterSpec {
        self.character(skin)
            .and_then(|d| d.spec.as_ref())
            .unwrap_or_else(|| default_character_spec())
    }

    /// `getCharacterSize(skin)` as the tooltip and bubble code calls it: `(w, h)` of the first
    /// frame of the skin's data, falling back to the FIRST skin's data for an unknown id. On the
    /// client the pixel rows are absent, so this is 16x32 except for a legacy entry.
    pub fn character_size(&self, skin: &str) -> (u32, u32) {
        let data = self.character(skin).or_else(|| {
            self.characters
                .as_ref()
                .and_then(|l| l.first())
                .map(|(_, d)| d)
        });
        data.and_then(|d| d.legacy_frame).unwrap_or((16, 32))
    }

    /// `setPetTemplates(dogs, cats, birds)`: a pet without a spec gets `PET_SPRITE_SPEC`.
    pub fn set_pet_templates(
        &mut self,
        dogs: Vec<TemplateData>,
        cats: Vec<TemplateData>,
        birds: Vec<TemplateData>,
    ) {
        let fill = |mut v: Vec<TemplateData>| {
            for d in &mut v {
                if d.spec.is_none() {
                    d.spec = Some(pet_sprite_spec().clone());
                }
            }
            v
        };
        self.dogs = fill(dogs);
        self.cats = fill(cats);
        self.birds = fill(birds);
    }

    fn pets(&self, kind: &str) -> Option<&[TemplateData]> {
        match kind {
            "dog" => Some(&self.dogs),
            "cat" => Some(&self.cats),
            "bird" => Some(&self.birds),
            _ => None,
        }
    }

    /// `arr?.[variant % (arr.length || 1)]` with JS `%` (the sign follows the dividend, so a
    /// negative variant indexes nothing).
    fn pet_at(&self, kind: &str, variant: i64) -> Option<&TemplateData> {
        let arr = self.pets(kind)?;
        let idx = variant % (arr.len().max(1) as i64);
        usize::try_from(idx).ok().and_then(|i| arr.get(i))
    }

    /// `getPetSpec(kind, variant)`: the variant's spec (reduced modulo the number of templates of
    /// that kind: the asymmetry with the sheet id `{kind}_{variant}`, which uses the variant as is),
    /// else `PET_SPRITE_SPEC`.
    pub fn pet_spec(&self, kind: &str, variant: i64) -> &CharacterSpec {
        self.pet_at(kind, variant)
            .and_then(|d| d.spec.as_ref())
            .unwrap_or_else(|| pet_sprite_spec())
    }

    /// `getLoadedPetVariantCount(kind)`.
    pub fn loaded_pet_variant_count(&self, kind: &str) -> usize {
        self.pets(kind).map_or(0, <[TemplateData]>::len)
    }

    /// `getPetRoster()`: dog, cat, bird in that order, each with its variants.
    pub fn pet_roster(&self) -> Vec<PetRosterEntry> {
        let mut out = Vec::new();
        for kind in PetKind::ALL {
            for (variant, data) in self.pets(kind.as_str()).unwrap_or(&[]).iter().enumerate() {
                out.push(PetRosterEntry {
                    kind: *kind,
                    variant,
                    data: data.clone(),
                });
            }
        }
        out
    }

    /// `getPetConfig(kind, variant)`: `resolvePetConfig(arr?.[index]?.petConfig)`.
    pub fn pet_config(&self, kind: &str, variant: i64) -> PetConfig {
        match self
            .pet_at(kind, variant)
            .and_then(|d| d.pet_config.as_ref())
        {
            Some(c) => resolve_pet_config(Some(c)),
            None => DEFAULT_PET_CONFIG,
        }
    }

    /// `getPetPosePlaybackLength(kind, variant, pose)`. With no sheet known, the columns are what
    /// the spec's tracks add up to; pass `sheet_columns` once the sheet is registered.
    pub fn pet_pose_playback_length(
        &self,
        kind: &str,
        variant: i64,
        pose_name: &str,
        sheet_columns: Option<u32>,
    ) -> u32 {
        let spec = self.pet_spec(kind, variant);
        pose::pose_playback_length(
            Some(spec),
            pose_name,
            sheet_columns.unwrap_or_else(|| spec.frame_count()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn data(name: &str) -> TemplateData {
        TemplateData {
            name: Some(name.into()),
            ..TemplateData::default()
        }
    }

    #[test]
    fn before_any_load() {
        let s = TemplateStore::new();
        assert!(s.skin_ids().is_empty());
        assert_eq!(s.first_skin_id(), "char_0");
        assert_eq!(s.loaded_character_count(), 6);
        assert_eq!(s.skin_spec("char_0"), default_character_spec());
        assert_eq!(s.character_size("char_0"), (16, 32));
        assert_eq!(s.pet_spec("dog", 0), pet_sprite_spec());
        assert_eq!(s.loaded_pet_variant_count("dog"), 0);
        assert!(s.character_templates().is_none());
    }

    #[test]
    fn upsert_appends_or_replaces_in_place_and_remove_is_tolerant() {
        let mut s = TemplateStore::new();
        s.set_character_templates(vec![("a".into(), data("A")), ("b".into(), data("B"))]);
        s.upsert_character_template("pa:x", data("X"));
        s.upsert_character_template("a", data("A2"));
        assert_eq!(s.skin_ids(), ["a", "b", "pa:x"]);
        assert_eq!(
            s.character_templates().unwrap()[0].1.name.as_deref(),
            Some("A2")
        );
        s.remove_character_template("pa:x");
        s.remove_character_template("nope");
        assert_eq!(s.skin_ids(), ["a", "b"]);
        assert_eq!(s.loaded_character_count(), 2);
    }

    #[test]
    fn skin_spec_has_no_first_skin_fallback_but_size_does() {
        let mut s = TemplateStore::new();
        let mut first = data("A");
        first.legacy_frame = Some((16, 48));
        s.set_character_templates(vec![("a".into(), first)]);
        assert_eq!(s.skin_spec("unknown"), default_character_spec());
        assert_eq!(s.character_size("unknown"), (16, 48));
        assert_eq!(s.character_size("a"), (16, 48));
    }

    #[test]
    fn pet_variants_wrap_with_js_modulo() {
        let mut s = TemplateStore::new();
        let mut walk_only = data("Emma");
        walk_only.spec = Some(CharacterSpec {
            frame_w: 16,
            frame_h: 16,
            tracks: vec![crate::spec::Track {
                name: "walk".into(),
                frames: 3,
                play: crate::spec::Play::PingPong,
            }],
        });
        s.set_pet_templates(vec![walk_only.clone(), data("Dackel")], vec![], vec![]);
        assert_eq!(s.pet_spec("dog", 0).tracks.len(), 1);
        assert_eq!(s.pet_spec("dog", 2).tracks.len(), 1);
        assert_eq!(s.pet_spec("dog", 1), pet_sprite_spec());
        assert_eq!(s.pet_spec("dog", -1), pet_sprite_spec());
        assert_eq!(s.pet_spec("bird", 5), pet_sprite_spec());
        assert_eq!(s.pet_spec("lizard", 0), pet_sprite_spec());
        assert_eq!(s.pet_roster().len(), 2);
        assert_eq!(s.pet_pose_playback_length("dog", 0, "walk", None), 4);
        assert_eq!(s.pet_config("dog", 7), DEFAULT_PET_CONFIG);
    }

    #[test]
    fn wire_entry_decoding() {
        let d = TemplateData::from_wire(&json!({
            "name":"Nora","url":"/art/character/char_0?v=1","artFrame":{"w":16,"h":32},
            "spec":{"frame":{"w":16,"h":32},"tracks":[{"name":"walk","frames":3,"play":"pingpong"}]}
        }));
        assert_eq!(d.sheet_frame(), (16, 32));
        assert_eq!(d.legacy_frame, None);
        let legacy =
            TemplateData::from_wire(&json!({"down":[[["#fff","#fff"],["#fff","#fff"],["",""]]]}));
        assert_eq!(legacy.legacy_frame, Some((2, 3)));
        assert_eq!(TemplateData::from_wire(&json!({})).sheet_frame(), (16, 32));
    }
}
