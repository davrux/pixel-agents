//! Character, pet, avatar, effect and vehicle sheets (RENDER-12, RENDER-13).
//!
//! Each sheet is one PNG fetched with our credentials through `pa_client_core::server_io::get`
//! (`/art/<kind>/<id>?v=<hash>`, `/art/effect/<id>`, `/art/vehicle/<id>`) and registered under an
//! id with its frame size, exactly as `client/src/art/sheetStore.ts` registers it:
//! `cols = floor(w / frameW)`, `rows = floor(h / frameH)`. Not through Bevy's asset server: the
//! `server://` source maps to `/assets/`, and the art lives under `/art/`.
//!
//! The ids: a character skin's own id (`char_3`, `pa:<user>`), a pet `<kind>_<index>`, an effect
//! `fx:<id>`, a vehicle `veh:<id>`.

use std::collections::HashMap;

use bevy::asset::RenderAssetUsages;
use bevy::image::{CompressedImageFormats, ImageAddressMode, ImageSampler, ImageSamplerDescriptor, ImageType};
use bevy::prelude::*;
use bevy::tasks::futures_lite::future::{block_on, poll_once};
use bevy::tasks::{IoTaskPool, Task};
use pa_client_core::net::ServerMsg;
use pa_client_core::server_io::{ServerAccess, get};
use serde_json::Value;

use crate::shared::character_spec::{CharacterSpec, default_character_spec, pet_sprite_spec, resolve_character_spec};
use crate::shared::effects::EFFECT_SHEETS;
use crate::shared::helmet::{HelmetStyle, derived_helmet};
use crate::shared::kart::{VEHICLE_ART, VEHICLE_H, VEHICLE_W};

/// One registered sheet.
#[derive(Clone, Debug)]
pub struct Sheet {
    pub image: Handle<Image>,
    pub frame_w: u32,
    pub frame_h: u32,
    pub cols: u32,
    pub rows: u32,
    /// Colours for a driver whose helmet is not chosen (characters only).
    pub helmet: Option<HelmetStyle>,
}

impl Sheet {
    /// `sheetCellFrame`: the source rect, whether to mirror (3-row sheet facing left) and the
    /// seated shift. `dir` is the `Direction` enum (0 down, 1 left, 2 right, 3 up).
    pub fn cell(&self, dir: u8, col: u32, seated: bool) -> CellRect {
        let c = col.min(self.cols.saturating_sub(1));
        let want = pa_world::Dir::from_u8(dir).sheet_row();
        let mirror = want == 3 && self.rows < 4;
        let row = if mirror {
            2
        } else {
            want.min(self.rows.saturating_sub(1))
        };
        let shift = if seated {
            2.max((self.frame_h as f32 * 0.28).round() as u32).min(self.frame_h - 1)
        } else {
            0
        };
        let (x, y) = ((c * self.frame_w) as f32, (row * self.frame_h) as f32);
        CellRect {
            rect: Rect::new(x, y, x + self.frame_w as f32, y + (self.frame_h - shift) as f32),
            mirror,
            shift: shift as f32,
        }
    }

    /// `sheetRowFrame`: a cell by row, no mirror and no shift (vehicles, effect frames).
    pub fn row_cell(&self, row: u32, col: u32) -> Rect {
        let c = col.min(self.cols.saturating_sub(1));
        let r = row.min(self.rows.saturating_sub(1));
        let (x, y) = ((c * self.frame_w) as f32, (r * self.frame_h) as f32);
        Rect::new(x, y, x + self.frame_w as f32, y + self.frame_h as f32)
    }
}

/// A resolved cell: the visible part of the frame (the seated shift clips its bottom rows; drawn
/// bottom-anchored that is the same as shifting the picture down inside its box).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellRect {
    pub rect: Rect,
    pub mirror: bool,
    pub shift: f32,
}

/// The art the world is drawn from, by sheet id.
#[derive(Resource, Default)]
pub struct ArtStore {
    sheets: HashMap<String, Sheet>,
    /// `getSkinSpec`: the spec a skin's entry carried.
    specs: HashMap<String, CharacterSpec>,
    /// `getPetSpec`: per kind (dog, cat, bird), the specs in roster order.
    pet_specs: [Vec<CharacterSpec>; 3],
    /// The URL last asked for per id, so a slow older fetch cannot overwrite a newer sheet.
    wanted: HashMap<String, String>,
    pending: Vec<Fetch>,
    /// Bumped whenever a sheet registers or goes — the pace wakes on it.
    pub generation: u64,
    effects_requested: bool,
}

struct Fetch {
    id: String,
    url: String,
    frame: (u32, u32),
    repeat: bool,
    helmet: bool,
    task: Task<Result<Vec<u8>, String>>,
}

impl ArtStore {
    pub fn sheet(&self, id: &str) -> Option<&Sheet> {
        self.sheets.get(id)
    }

    /// `getSkinSpec`: the skin's spec, else the default.
    pub fn skin_spec(&self, skin: &str) -> CharacterSpec {
        self.specs.get(skin).cloned().unwrap_or_else(default_character_spec)
    }

    /// `getPetSpec(kind, variant)`: the modulo applies to the SPEC, not to the sheet id.
    pub fn pet_spec(&self, kind: u8, variant: u8) -> CharacterSpec {
        let list = &self.pet_specs[match kind {
            1 => 1,
            2 => 2,
            _ => 0,
        }];
        if list.is_empty() {
            return pet_sprite_spec();
        }
        list[variant as usize % list.len()].clone()
    }

    fn request(
        &mut self,
        access: &ServerAccess,
        id: String,
        url: String,
        frame: (u32, u32),
        repeat: bool,
        helmet: bool,
    ) {
        if self.wanted.get(&id) == Some(&url) {
            return;
        }
        self.wanted.insert(id.clone(), url.clone());
        let access = access.clone();
        let u = url.clone();
        let task = IoTaskPool::get().spawn(async move { get(&access, &u).await.map_err(|e| e.to_string()) });
        self.pending.push(Fetch {
            id,
            url,
            frame,
            repeat,
            helmet,
            task,
        });
    }

    fn forget(&mut self, id: &str) {
        self.sheets.remove(id);
        self.specs.remove(id);
        self.wanted.remove(id);
        self.generation += 1;
    }
}

/// The frame size an entry names: `artFrame ?? spec.frame`, default 16×32.
fn entry_frame(e: &Value) -> (u32, u32) {
    let f = e.get("artFrame").or_else(|| e.get("spec").and_then(|s| s.get("frame")));
    let dim = |k: &str, d: u32| {
        f.and_then(|f| f.get(k))
            .and_then(Value::as_f64)
            .filter(|v| *v >= 1.0)
            .map(|v| (v as u32).min(64))
            .unwrap_or(d)
    };
    (dim("w", 16), dim("h", 32))
}

fn entry_spec(e: &Value) -> CharacterSpec {
    resolve_character_spec(e.get("spec"))
}

pub struct ArtPlugin;

impl Plugin for ArtPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ArtStore>()
            .add_systems(Update, (on_messages, request_constant_sheets, finish_fetches).chain());
    }
}

fn on_messages(mut msgs: MessageReader<ServerMsg>, access: Option<Res<ServerAccess>>, mut store: ResMut<ArtStore>) {
    let Some(access) = access else {
        msgs.clear();
        return;
    };
    for m in msgs.read() {
        match m.ty.as_str() {
            "characterSpritesLoaded" => {
                for c in m.body.get("characters").and_then(Value::as_array).into_iter().flatten() {
                    let Some(id) = c.get("id").and_then(Value::as_str) else {
                        continue;
                    };
                    let data = c.get("data").cloned().unwrap_or(Value::Null);
                    if data.get("spec").is_some() {
                        store.specs.insert(id.to_owned(), entry_spec(&data));
                    } else {
                        store.specs.remove(id);
                    }
                    if let Some(url) = data.get("url").and_then(Value::as_str) {
                        store.request(&access, id.to_owned(), url.to_owned(), entry_frame(&data), false, true);
                    }
                }
            }
            "playerAvatar" => {
                let id = m.str("id");
                if id.is_empty() {
                    continue;
                }
                if m.body.get("spec").is_some() {
                    store.specs.insert(id.to_owned(), entry_spec(&m.body));
                }
                if let Some(url) = m.body.get("url").and_then(Value::as_str) {
                    store.request(
                        &access,
                        id.to_owned(),
                        url.to_owned(),
                        entry_frame(&m.body),
                        false,
                        true,
                    );
                }
            }
            "playerAvatarGone" => {
                let id = m.str("id").to_owned();
                store.forget(&id);
            }
            "petSpritesLoaded" => {
                for (k, key) in ["dogs", "cats", "birds"].iter().enumerate() {
                    let list: Vec<Value> = m.body.get(*key).and_then(Value::as_array).cloned().unwrap_or_default();
                    store.pet_specs[k] = list
                        .iter()
                        .map(|e| {
                            if e.get("spec").is_some() {
                                resolve_character_spec(e.get("spec"))
                            } else {
                                pet_sprite_spec()
                            }
                        })
                        .collect();
                    let kind = crate::shared::warp::pet_kind_name(k as u8);
                    for (i, e) in list.iter().enumerate() {
                        if let Some(url) = e.get("url").and_then(Value::as_str) {
                            let frame = if e.get("artFrame").is_some() || e.get("spec").is_some() {
                                entry_frame(e)
                            } else {
                                (16, 16)
                            };
                            store.request(&access, format!("{kind}_{i}"), url.to_owned(), frame, false, false);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// The effect and vehicle sheets: constant ids, fetched once (the loading phase's two batches) —
/// once we are in the world, since the art is gated and the desktop signs in first.
fn request_constant_sheets(
    access: Option<Res<ServerAccess>>,
    phase: Res<pa_client_core::app::AppPhase>,
    mut store: ResMut<ArtStore>,
) {
    let Some(access) = access else { return };
    if store.effects_requested || *phase != pa_client_core::app::AppPhase::World {
        return;
    }
    store.effects_requested = true;
    for s in EFFECT_SHEETS {
        let repeat = s.id == "matrix-rain" || s.id == "beam";
        store.request(
            &access,
            format!("fx:{}", s.id),
            format!("/art/effect/{}", s.id),
            (s.frame_w, s.frame_h),
            repeat,
            false,
        );
    }
    for v in VEHICLE_ART {
        store.request(
            &access,
            format!("veh:{v}"),
            format!("/art/vehicle/{v}"),
            (VEHICLE_W, VEHICLE_H),
            false,
            false,
        );
    }
}

fn finish_fetches(mut store: ResMut<ArtStore>, mut images: ResMut<Assets<Image>>) {
    let mut done = Vec::new();
    store.pending.retain_mut(|f| match block_on(poll_once(&mut f.task)) {
        Some(r) => {
            done.push((f.id.clone(), f.url.clone(), f.frame, f.repeat, f.helmet, r));
            false
        }
        None => true,
    });
    for (id, url, frame, repeat, helmet, result) in done {
        if store.wanted.get(&id) != Some(&url) {
            continue; // superseded or forgotten meanwhile
        }
        let bytes = match result {
            Ok(b) => b,
            Err(e) => {
                warn!("[art] could not load {url}: {e}");
                continue;
            }
        };
        let sampler = if repeat {
            ImageSampler::Descriptor(ImageSamplerDescriptor {
                address_mode_u: ImageAddressMode::Repeat,
                address_mode_v: ImageAddressMode::Repeat,
                ..ImageSamplerDescriptor::nearest()
            })
        } else {
            ImageSampler::nearest()
        };
        let image = match Image::from_buffer(
            &bytes,
            ImageType::Extension("png"),
            CompressedImageFormats::NONE,
            true,
            sampler,
            RenderAssetUsages::RENDER_WORLD | RenderAssetUsages::MAIN_WORLD,
        ) {
            Ok(i) => i,
            Err(e) => {
                warn!("[art] {url} is not a PNG: {e}");
                continue;
            }
        };
        let (w, h) = (image.width(), image.height());
        let derived = helmet.then(|| derived_helmet(&down_first_frame(&image, frame)));
        let sheet = Sheet {
            image: images.add(image),
            frame_w: frame.0,
            frame_h: frame.1,
            cols: (w / frame.0.max(1)).max(1),
            rows: (h / frame.1.max(1)).max(1),
            helmet: derived,
        };
        store.sheets.insert(id, sheet);
        store.generation += 1;
    }
}

/// The pixels of the down row's first frame, `None` = transparent (`sheetTemplate(skin).down[0]`).
fn down_first_frame(image: &Image, frame: (u32, u32)) -> Vec<Vec<Option<u32>>> {
    let Some(data) = image.data.as_ref() else {
        return Vec::new();
    };
    let (w, h) = (image.width(), image.height());
    if data.len() < (w * h * 4) as usize {
        return Vec::new();
    }
    let mut rows = Vec::new();
    for y in 0..frame.1.min(h) {
        let mut line = Vec::new();
        for x in 0..frame.0.min(w) {
            let i = ((y * w + x) * 4) as usize;
            let (r, g, b, a) = (data[i], data[i + 1], data[i + 2], data[i + 3]);
            line.push((a > 0).then_some(((r as u32) << 16) | ((g as u32) << 8) | b as u32));
        }
        rows.push(line);
    }
    rows
}
