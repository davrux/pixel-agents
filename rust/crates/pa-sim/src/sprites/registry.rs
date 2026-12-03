//! The engine-relevant half of `shared/src/office/sprites/spriteData.ts`: which skins exist (for
//! the diverse-skin pick), and per pet variant its spec, sheet width and config (for spawning,
//! behaviour switches and the frame advance). No pixels — the server never needs them.
//!
//! A module-global in TypeScript; a value here, owned by the `OfficeState` that reads it.

use super::character_spec::{CharacterSpec, PetConfig, pet_sprite_spec, resolve_pet_config};
use super::pose_frames::pose_playback_length;
use crate::types::PetKind;

/// One character skin: its stable id and, when the art states one, its spec.
#[derive(Clone, Debug, PartialEq)]
pub struct SkinTemplate {
    pub id: String,
    pub spec: Option<CharacterSpec>,
}

/// One pet variant as loaded (`LoadedPetData`, minus pixels).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct PetTemplate {
    pub name: Option<String>,
    /// An editor override's spec; absent → `PET_SPRITE_SPEC`.
    pub spec: Option<CharacterSpec>,
    /// Columns in the sheet's down row, when the art is present.
    pub columns: Option<u32>,
    /// The stored `petConfig`, raw — normalised by `resolve_pet_config` on load.
    pub pet_config: Option<serde_json::Value>,
}

#[derive(Clone, Debug)]
struct LoadedPet {
    spec: CharacterSpec,
    columns: u32,
    config: PetConfig,
}

/// The sprite roster the engine consults.
#[derive(Clone, Debug, Default)]
pub struct SpriteRegistry {
    skins: Option<Vec<SkinTemplate>>,
    pets: [Vec<LoadedPet>; 3],
}

fn kind_index(kind: PetKind) -> usize {
    match kind {
        PetKind::Dog => 0,
        PetKind::Cat => 1,
        PetKind::Bird => 2,
    }
}

impl SpriteRegistry {
    pub fn new() -> SpriteRegistry {
        SpriteRegistry::default()
    }

    /// `setCharacterTemplates`.
    pub fn set_character_templates(&mut self, list: Vec<SkinTemplate>) {
        self.skins = Some(list);
    }

    /// `upsertCharacterTemplate` (a per-player avatar).
    pub fn upsert_character_template(&mut self, t: SkinTemplate) {
        let list = self.skins.get_or_insert_with(Vec::new);
        match list.iter_mut().find(|c| c.id == t.id) {
            Some(slot) => *slot = t,
            None => list.push(t),
        }
    }

    /// `removeCharacterTemplate`.
    pub fn remove_character_template(&mut self, id: &str) {
        if let Some(list) = &mut self.skins {
            list.retain(|c| c.id != id);
        }
    }

    /// `firstSkinId`.
    pub fn first_skin_id(&self) -> String {
        self.skins
            .as_ref()
            .and_then(|l| l.first())
            .map(|c| c.id.clone())
            .unwrap_or_else(|| "char_0".to_owned())
    }

    /// `getSkinIds`.
    pub fn skin_ids(&self) -> impl Iterator<Item = &str> {
        self.skins.iter().flatten().map(|c| c.id.as_str())
    }

    pub fn skin_count(&self) -> usize {
        self.skins.as_ref().map_or(0, Vec::len)
    }

    /// `getSkinSpec`.
    pub fn skin_spec(&self, skin: &str) -> Option<&CharacterSpec> {
        self.skins
            .iter()
            .flatten()
            .find(|c| c.id == skin)
            .and_then(|c| c.spec.as_ref())
    }

    /// `setPetTemplates`: the configs are normalised once here (the `getPetConfig` memo).
    pub fn set_pet_templates(&mut self, dogs: Vec<PetTemplate>, cats: Vec<PetTemplate>, birds: Vec<PetTemplate>) {
        let load = |list: Vec<PetTemplate>| -> Vec<LoadedPet> {
            list.into_iter()
                .map(|t| {
                    let spec = t.spec.unwrap_or_else(pet_sprite_spec);
                    let columns = t
                        .columns
                        .filter(|c| *c > 0)
                        .unwrap_or_else(|| spec.tracks.iter().map(|t| t.frames).sum());
                    LoadedPet {
                        config: resolve_pet_config(t.pet_config.as_ref()),
                        spec,
                        columns,
                    }
                })
                .collect()
        };
        self.pets = [load(dogs), load(cats), load(birds)];
    }

    /// `getLoadedPetVariantCount`.
    pub fn pet_variant_count(&self, kind: PetKind) -> u32 {
        self.pets[kind_index(kind)].len() as u32
    }

    fn pet(&self, kind: PetKind, variant: u32) -> Option<&LoadedPet> {
        let arr = &self.pets[kind_index(kind)];
        if arr.is_empty() {
            return None;
        }
        arr.get(variant as usize % arr.len())
    }

    /// `getPetConfig`: the normalised config of a variant (default when none is loaded).
    pub fn pet_config(&self, kind: PetKind, variant: u32) -> PetConfig {
        self.pet(kind, variant)
            .map(|p| p.config)
            .unwrap_or_else(|| resolve_pet_config(None))
    }

    /// `getPetPosePlaybackLength`: from the spec, as arithmetic — the same function the client
    /// times its animation with, so the two cannot drift.
    pub fn pet_pose_playback_length(&self, kind: PetKind, variant: u32, pose: &str) -> u32 {
        match self.pet(kind, variant) {
            Some(p) => pose_playback_length(Some(&p.spec), pose, p.columns),
            None => {
                let spec = pet_sprite_spec();
                let cols = spec.tracks.iter().map(|t| t.frames).sum();
                pose_playback_length(Some(&spec), pose, cols)
            }
        }
    }
}
