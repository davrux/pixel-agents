//! Import (EDITORS-44, EDITORS-45): a character from an exported `.png` plus its `.json`
//! manifest, and single frames out of any PNG through a cell grid
//! (`importCharacterFiles`, `wireImport`, `cellFromPointer`, `importCell`).

use pa_media::RgbaImage;
use pa_media::png::{DecodeOpts, decode_png};
use pa_shared::spec::{CharacterSpec, resolve_character_spec, spec_frame_count};

use crate::model::{Dir, EditSession, MAX_FRAMES, derive_spec_tracks, frame_label_for};
use crate::sprite::Frame;

/// A file the shell picked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickedFile {
    /// The file name.
    pub name: String,
    /// The MIME type the picker reported (may be empty).
    pub mime: String,
    /// The bytes.
    pub bytes: Vec<u8>,
}

impl PickedFile {
    /// `isJson`: a name ending `.json` (any case) or the MIME type `application/json`.
    pub fn is_json(&self) -> bool {
        self.name.to_ascii_lowercase().ends_with(".json") || self.mime == "application/json"
    }
}

/// A validated import, ready to be confirmed and applied.
#[derive(Debug, Clone)]
pub struct ImportPlan {
    /// The PNG's file name (for the confirmation).
    pub png_name: String,
    /// Whether a manifest came with it.
    pub with_manifest: bool,
    /// The decoded sheet.
    pub image: RgbaImage,
    /// The spec the sheet is cut by.
    pub spec: CharacterSpec,
}

/// What the confirmation asks (`Replace <name or id> with <png file name>?`, danger, `Replace`).
pub fn confirm_message(session: &EditSession, plan: &ImportPlan) -> String {
    format!("Replace {} with {}?", session.display_name(), plan.png_name)
}

/// `importCharacterFiles` up to the confirmation: every check in the TS order, with its words.
pub fn plan_import(session: &EditSession, files: &[PickedFile]) -> Result<ImportPlan, String> {
    let png = files.iter().find(|f| !f.is_json());
    let manifest = files.iter().find(|f| f.is_json());
    let Some(png) = png else {
        return Err("Pick the exported .png (plus its .json)".to_owned());
    };
    let mut spec: Option<CharacterSpec> = None;
    if let Some(m) = manifest {
        let parsed = std::str::from_utf8(&m.bytes)
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(t).ok());
        match parsed {
            Some(v) => spec = Some(resolve_character_spec(Some(&v))),
            None => return Err(format!("{} is not valid JSON", m.name)),
        }
    }
    // DEV-ED-1: pixels are read exactly, not through the premultiplied round trip of a canvas.
    let image = decode_png(&png.bytes, DecodeOpts::default())
        .map_err(|_| "Could not load image".to_owned())?;
    let (iw, ih) = (image.width, image.height);
    let spec = match spec {
        Some(s) => s,
        None => {
            // No manifest: the default 16x32 layout; only the frame count is free.
            let (w, h) = (16u32, 32u32);
            let rows_in_file = f64::from(ih) / f64::from(h);
            if !((rows_in_file - 4.0).abs() < f64::EPSILON
                || (rows_in_file - 3.0).abs() < f64::EPSILON)
                || iw % w != 0
                || iw == 0
            {
                return Err("Frame size unknown — include the exported .json".to_owned());
            }
            CharacterSpec {
                frame_w: w,
                frame_h: h,
                tracks: derive_spec_tracks((iw / w) as usize, session.cfg().tracks),
            }
        }
    };
    let (w, h) = (spec.frame_w, spec.frame_h);
    let frames = spec_frame_count(&spec);
    if frames > MAX_FRAMES {
        return Err(format!("Too many frames ({frames}, max {MAX_FRAMES})"));
    }
    if iw < frames * w || ih < 3 * h {
        return Err(format!("Sheet too small — need {}×{}px", frames * w, 3 * h));
    }
    Ok(ImportPlan {
        png_name: png.name.clone(),
        with_manifest: manifest.is_some(),
        image,
        spec,
    })
}

/// The part of `importCharacterFiles` after the user confirmed. Returns the status line.
pub fn apply_import(session: &mut EditSession, plan: &ImportPlan) -> String {
    let (w, h) = (plan.spec.frame_w as usize, plan.spec.frame_h as usize);
    let frames = spec_frame_count(&plan.spec) as usize;
    session.w = w as u32;
    session.h = h as u32;
    let img = &plan.image;
    // Every row the sheet has: a four-row sheet carries authored left art.
    let rows_present = (img.height as usize / h).clamp(1, 4);
    let take = |row: usize| -> Vec<Frame> {
        (0..frames)
            .map(|f| Frame::from_image(img, f * w, row * h, w, h))
            .collect()
    };
    for (row, dir) in Dir::ALL.iter().take(rows_present).enumerate() {
        let v = take(row);
        match dir {
            Dir::Down => session.work.down = v,
            Dir::Up => session.work.up = v,
            Dir::Right => session.work.right = v,
            Dir::Left => session.work.left = Some(v),
        }
    }
    if rows_present < 4 {
        session.work.left = None;
    }
    session.spec = plan.spec.clone();
    session.ensure_spec();
    session.frame = session.frame.min(frames.saturating_sub(1));
    session.selection = None;
    session.dirty = true;
    session.restart_preview();
    if plan.with_manifest {
        format!("Imported {frames} frames · {w}×{h} ✓")
    } else {
        format!("Imported {frames} frames · default layout ✓")
    }
}

/// The cell grid laid over a loaded sheet (`imp`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImportGrid {
    /// Cell width.
    pub cw: i32,
    /// Cell height.
    pub ch: i32,
    /// Offset x.
    pub ox: i32,
    /// Offset y.
    pub oy: i32,
    /// Gap x.
    pub gx: i32,
    /// Gap y.
    pub gy: i32,
    /// Zoom.
    pub scale: i32,
}

impl Default for ImportGrid {
    fn default() -> Self {
        ImportGrid {
            cw: 16,
            ch: 32,
            ox: 0,
            oy: 0,
            gx: 0,
            gy: 0,
            scale: 3,
        }
    }
}

impl ImportGrid {
    /// What loading a PNG does: the cell becomes the frame size, offset and gap are reset and the
    /// zoom is `max(1, min(8, floor(360 / width) || 1))`.
    pub fn after_load(frame_w: u32, frame_h: u32, image_w: u32) -> ImportGrid {
        let z = 360 / image_w.max(1);
        ImportGrid {
            cw: frame_w as i32,
            ch: frame_h as i32,
            ox: 0,
            oy: 0,
            gx: 0,
            gy: 0,
            scale: if z == 0 { 1 } else { (z as i32).clamp(1, 8) },
        }
    }

    /// One grid input's `oninput`: `clamp(round(Number(v) || min), min, max)`.
    pub fn parse_input(text: &str, min: i32, max: i32) -> i32 {
        let n = pa_shared::js::string_to_number(text);
        let n = if pa_shared::js::num_truthy(n) {
            n
        } else {
            f64::from(min)
        };
        let r = pa_shared::js::math_round(n);
        if r.is_nan() {
            min
        } else {
            r.clamp(f64::from(min), f64::from(max)) as i32
        }
    }

    /// `impCols`.
    pub fn cols(&self, image_w: u32) -> i32 {
        ((image_w as i32 - self.ox + self.gx).div_euclid(self.cw + self.gx)).max(0)
    }

    /// `impRows`.
    pub fn rows(&self, image_h: u32) -> i32 {
        ((image_h as i32 - self.oy + self.gy).div_euclid(self.ch + self.gy)).max(0)
    }

    /// `cellFromPointer` for a point in IMAGE pixels (already divided by the zoom): `None` for a
    /// point before the offset, outside the grid or in a gap.
    pub fn cell_at(&self, px: f32, py: f32, image: (u32, u32)) -> Option<(i32, i32)> {
        let (ox, oy) = (self.ox as f32, self.oy as f32);
        if px < ox || py < oy {
            return None;
        }
        let col = ((px - ox) / (self.cw + self.gx) as f32).floor() as i32;
        let row = ((py - oy) / (self.ch + self.gy) as f32).floor() as i32;
        if col < 0 || row < 0 || col >= self.cols(image.0) || row >= self.rows(image.1) {
            return None;
        }
        if (px - ox) - (col * (self.cw + self.gx)) as f32 > self.cw as f32
            || (py - oy) - (row * (self.ch + self.gy)) as f32 > self.ch as f32
        {
            return None;
        }
        Some((col, row))
    }
}

/// `importCell`: the source rect of cell `(col, row)` drawn nearest-neighbour into a `W x H`
/// frame (a canvas with smoothing off), replacing the selected frame. Returns the status.
pub fn import_cell(
    session: &mut EditSession,
    img: &RgbaImage,
    grid: &ImportGrid,
    col: i32,
    row: i32,
) -> String {
    let sx = grid.ox + col * (grid.cw + grid.gx);
    let sy = grid.oy + row * (grid.ch + grid.gy);
    let (w, h) = (session.w as usize, session.h as usize);
    let frame = scaled_cell(img, sx, sy, grid.cw, grid.ch, w, h);
    let i = session.frame;
    let d = session.dir;
    if d == Dir::Left {
        session.ensure_left();
    }
    let v: &mut Vec<Frame> = match d {
        Dir::Down => &mut session.work.down,
        Dir::Up => &mut session.work.up,
        Dir::Right => &mut session.work.right,
        Dir::Left => session.work.left.get_or_insert_with(Vec::new),
    };
    if i < v.len() {
        v[i] = frame;
    }
    session.dirty = true;
    format!(
        "Imported into {} · {} ✓",
        d.label(),
        frame_label_for(&session.spec, session.frame, session.cfg().tracks)
    )
}

/// `drawImage(img, sx, sy, cw, ch, 0, 0, w, h)` with smoothing off, read back as a frame.
///
/// The source pixel of a destination pixel is the one under its centre, and a centre that falls
/// exactly on a pixel boundary takes the LOWER pixel: `ceil((2x + 1) * cw / 2w) - 1`. That is what
/// headless Chromium 156 does (`tests/fixtures/import_cell.json`; the plain `floor` of the centre
/// differs on every upscale or downscale with a boundary hit). Pixels the source rect covers
/// outside the image are transparent.
pub fn scaled_cell(
    img: &RgbaImage,
    sx: i32,
    sy: i32,
    cw: i32,
    ch: i32,
    w: usize,
    h: usize,
) -> Frame {
    let mut out = Frame::empty(w, h);
    if cw <= 0 || ch <= 0 || w == 0 || h == 0 {
        return out;
    }
    let pick = |i: usize, src: i32, dst: usize| -> i32 {
        let num = (2 * i as i64 + 1) * i64::from(src);
        let den = 2 * dst as i64;
        ((num + den - 1) / den - 1) as i32
    };
    for y in 0..h {
        let src_y = sy + pick(y, ch, h);
        for x in 0..w {
            let src_x = sx + pick(x, cw, w);
            if src_x < 0 || src_y < 0 || src_x >= img.width as i32 || src_y >= img.height as i32 {
                continue;
            }
            let i = (src_y as usize * img.width as usize + src_x as usize) * 4;
            let p = &img.pixels[i..i + 4];
            out.set(x, y, crate::sprite::px(p[0], p[1], p[2], p[3]));
        }
    }
    out
}
