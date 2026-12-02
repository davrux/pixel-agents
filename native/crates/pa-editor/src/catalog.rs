//! What the editor reads from the rest of the client: the templates the server sent, the sheets
//! fetched for them and the few facts about the viewer (`characterTemplatesWithArt`,
//! `petRosterWithArt`, `templateWithArt`, `art/templates.ts`).

use std::collections::HashSet;

use pa_assets::ArtStore;
use pa_media::RgbaImage;
use pa_shared::enums::PetKind;
use pa_shared::names::is_player_avatar_skin;
use pa_shared::templates::{TemplateData, TemplateStore};

use crate::model::{Template, sheet_template};
use crate::sprite::Frame;

/// A borrowed view of the client's art and templates, built by pa-app for each call.
#[derive(Clone, Copy)]
pub struct Catalog<'a> {
    /// The fetched sheets.
    pub art: &'a ArtStore,
    /// The templates the server sent.
    pub templates: &'a TemplateStore,
    /// `bundledIds`: the skins that cannot be deleted (only reset).
    pub bundled_ids: &'a HashSet<String>,
    /// The viewer's own avatar id (`pa:<user>`), once the server announced it.
    pub my_avatar_id: Option<&'a str>,
    /// `assetsAdmin`: the viewer may edit the gallery.
    pub assets_admin: bool,
    /// The viewer's display name (the default of `Name for the new template:`).
    pub viewer_name: Option<&'a str>,
}

/// One row of a gallery list.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// The asset id.
    pub id: String,
    /// What the server sent about it.
    pub data: TemplateData,
}

impl Catalog<'_> {
    /// Whether a sheet exists for `id` (a template without art is invisible to the editor).
    pub fn has_art(&self, id: &str) -> bool {
        self.art.sheet(id)
    }

    fn data_of(&self, id: &str) -> Option<TemplateData> {
        if let Some(list) = self.templates.character_templates()
            && let Some((_, d)) = list.iter().find(|(i, _)| i == id)
        {
            return Some(d.clone());
        }
        self.templates
            .pet_roster()
            .into_iter()
            .find(|r| format!("{}_{}", r.kind.as_str(), r.variant) == id)
            .map(|r| r.data)
    }

    /// `templateWithArt(id, meta)`: the template with its pixels; `None` without a sheet.
    pub fn template(&self, id: &str) -> Option<Template> {
        let img = self.art.sheet_image(id)?;
        let info = self.art.sheet_info(id)?;
        let meta = self.data_of(id);
        Some(Template {
            id: id.to_owned(),
            name: meta.as_ref().and_then(|d| d.name.clone()),
            spec: meta.as_ref().and_then(|d| d.spec.clone()),
            pet_config: meta.as_ref().and_then(|d| d.pet_config.clone()),
            work: sheet_template(&img, info.frame_w, info.frame_h),
        })
    }

    /// `characterTemplatesWithArt()`: every skin with a sheet, in the server's order, avatars of
    /// players included.
    pub fn characters_with_art(&self) -> Vec<Entry> {
        self.templates
            .character_templates()
            .unwrap_or(&[])
            .iter()
            .filter(|(id, _)| self.has_art(id))
            .map(|(id, d)| Entry {
                id: id.clone(),
                data: d.clone(),
            })
            .collect()
    }

    /// The gallery's skins: [`Self::characters_with_art`] without the players' own (`pa:`).
    pub fn gallery_characters(&self) -> Vec<Entry> {
        self.characters_with_art()
            .into_iter()
            .filter(|e| !is_player_avatar_skin(&e.id))
            .collect()
    }

    /// `petRosterWithArt()`: dog, cat, bird in that order, each with its variants.
    pub fn pets_with_art(&self) -> Vec<(PetKind, usize, Entry)> {
        self.templates
            .pet_roster()
            .into_iter()
            .map(|r| {
                let id = format!("{}_{}", r.kind.as_str(), r.variant);
                (r.kind, r.variant, Entry { id, data: r.data })
            })
            .filter(|(_, _, e)| self.has_art(&e.id))
            .collect()
    }

    /// The templates of a category, as `getTemplates()` lists them.
    pub fn category_ids(&self, cat: crate::Category) -> Vec<String> {
        match cat {
            crate::Category::Character => self
                .characters_with_art()
                .into_iter()
                .map(|e| e.id)
                .collect(),
            crate::Category::Pet => self
                .pets_with_art()
                .into_iter()
                .map(|(_, _, e)| e.id)
                .collect(),
            crate::Category::Avatar => self
                .my_avatar_id
                .filter(|id| self.has_art(id))
                .map(|id| vec![id.to_owned()])
                .unwrap_or_default(),
        }
    }

    /// The thumbnail frame of a sheet: the front standing cell, column 1 when the sheet has one
    /// (`down[1] ?? down[0]`).
    pub fn thumbnail(&self, id: &str) -> Option<Frame> {
        let img = self.art.sheet_image(id)?;
        let info = self.art.sheet_info(id)?;
        Some(front_cell(&img, info.frame_w, info.frame_h))
    }

    /// Whether the viewer's own avatar has art (`characterTemplatesWithArt()` contains
    /// `myAvatarId`), which enables `Edit` and `Save as template`.
    pub fn my_avatar_has_art(&self) -> bool {
        self.my_avatar_id.is_some_and(|id| self.has_art(id))
    }
}

/// Row 0, column 1 (else 0) of a sheet.
pub fn front_cell(img: &RgbaImage, fw: u32, fh: u32) -> Frame {
    let (fw, fh) = (fw.max(1) as usize, fh.max(1) as usize);
    let cols = (img.width as usize / fw).max(1);
    let col = usize::from(cols > 1);
    Frame::from_image(img, col * fw, 0, fw, fh)
}
