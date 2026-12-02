//! The avatar generator's art (EDITORS-48, `client/src/editor/characterParts.ts`): the bundled
//! MetroCity part sheets, `composeFrame`, `composeAvatar` and `generatedSpec`.
//!
//! The three sheets are 24-column rows of 32x32 cells, one row per variant (skin 6, hair 8,
//! outfit 6). Frames are composited body, outfit, hair; the walk cycle is taken from the pack and
//! typing, reading and coffee are synthesised from the idle frame (a lean and a drawn prop).
//! Colours and pixel positions are those of the TypeScript, fixture-tested for every combination.

use std::sync::OnceLock;

use pa_media::RgbaImage;
use pa_media::png::{DecodeOpts, decode_png};
use pa_shared::spec::{CharacterSpec, Play, Track};

use crate::model::Work;
use crate::sprite::{Frame, Px, px};

/// `FRAME`: the cell size of the parts and of a generated avatar.
pub const FRAME: usize = 32;
/// `SKIN_COUNT`.
pub const SKIN_COUNT: usize = 6;
/// `HAIR_COUNT`.
pub const HAIR_COUNT: usize = 8;
/// `OUTFIT_COUNT`.
pub const OUTFIT_COUNT: usize = 6;
/// The name every generated avatar carries.
pub const AVATAR_NAME: &str = "Avatar";

const BODY_PNG: &[u8] = include_bytes!("../assets/charparts/body.png");
const HAIR_PNG: &[u8] = include_bytes!("../assets/charparts/hair.png");
const OUTFIT_PNG: &[u8] = include_bytes!("../assets/charparts/outfits.png");

/// A facing the generator composes (left is the engine's mirrored right).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Facing {
    /// Front.
    #[default]
    Down,
    /// Right (also drawn mirrored for left).
    Right,
    /// Back.
    Up,
}

impl Facing {
    fn cols(self) -> [usize; 6] {
        match self {
            Facing::Down => [0, 1, 2, 3, 4, 5],
            Facing::Right => [6, 7, 8, 9, 10, 11],
            Facing::Up => [12, 13, 14, 15, 16, 17],
        }
    }
}

/// `PartSelection`: `hair` and `outfit` of -1 mean none; `skin` always picks a body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartSelection {
    /// Skin row 0..5.
    pub skin: i32,
    /// Hair row 0..7 or -1.
    pub hair: i32,
    /// Outfit row 0..5 or -1.
    pub outfit: i32,
}

impl Default for PartSelection {
    /// EDITORS-75: skin 0, hair 0, outfit 0.
    fn default() -> Self {
        PartSelection {
            skin: 0,
            hair: 0,
            outfit: 0,
        }
    }
}

/// The three decoded part sheets.
#[derive(Debug, Clone)]
pub struct PartSheets {
    /// `body.png`, 768x192.
    pub body: RgbaImage,
    /// `hair.png`, 768x256.
    pub hair: RgbaImage,
    /// `outfits.png`, 768x192.
    pub outfit: RgbaImage,
}

impl PartSheets {
    /// The bundled sheets, decoded once. `None` only if the embedded files were damaged (the UI
    /// then says `Could not load character parts.`).
    pub fn bundled() -> Option<&'static PartSheets> {
        static SHEETS: OnceLock<Option<PartSheets>> = OnceLock::new();
        SHEETS
            .get_or_init(|| {
                let o = DecodeOpts::default();
                Some(PartSheets {
                    body: decode_png(BODY_PNG, o).ok()?,
                    hair: decode_png(HAIR_PNG, o).ok()?,
                    outfit: decode_png(OUTFIT_PNG, o).ok()?,
                })
            })
            .as_ref()
    }
}

/// One cell of a sheet drawn source-over onto `dst` (`drawCell`): straight alpha.
fn draw_cell(dst: &mut Frame, sheet: &RgbaImage, col: usize, row: usize) {
    let (sx, sy) = (col * FRAME, row * FRAME);
    for y in 0..FRAME {
        for x in 0..FRAME {
            let (ix, iy) = (sx + x, sy + y);
            if ix >= sheet.width as usize || iy >= sheet.height as usize {
                continue;
            }
            let i = (iy * sheet.width as usize + ix) * 4;
            let s = &sheet.pixels[i..i + 4];
            let a = u32::from(s[3]);
            if a == 0 {
                continue;
            }
            let d = dst.px[y * FRAME + x];
            if a == 255 || d[3] == 0 {
                dst.px[y * FRAME + x] = px(s[0], s[1], s[2], s[3]);
                continue;
            }
            // Source-over in straight alpha.
            let da = u32::from(d[3]);
            let oa = a + da * (255 - a) / 255;
            let ch = |sc: u8, dc: u8| -> u8 {
                let v = (u32::from(sc) * a * 255 + u32::from(dc) * da * (255 - a)) / (oa * 255);
                v.min(255) as u8
            };
            dst.px[y * FRAME + x] = px(ch(s[0], d[0]), ch(s[1], d[1]), ch(s[2], d[2]), oa as u8);
        }
    }
}

/// `composeFrame`: body, then outfit, then hair, for one frame column.
pub fn compose_frame(sheets: &PartSheets, sel: PartSelection, col: usize) -> Frame {
    let mut f = Frame::empty(FRAME, FRAME);
    let skin = sel.skin.clamp(0, SKIN_COUNT as i32 - 1) as usize;
    draw_cell(&mut f, &sheets.body, col, skin);
    if sel.outfit >= 0 {
        draw_cell(&mut f, &sheets.outfit, col, sel.outfit as usize);
    }
    if sel.hair >= 0 {
        draw_cell(&mut f, &sheets.hair, col, sel.hair as usize);
    }
    f
}

// ---- procedural animation synthesis ---------------------------------------------------------

const BOOK_FRAME: Px = [0x2a, 0x23, 0x20, 255];
const PAGE: Px = [0xf2, 0xef, 0xe6, 255];
const SPINE: Px = [0xc9, 0xc2, 0xb2, 255];
const TEXT: Px = [0x8f, 0x88, 0x7c, 255];
const PAGE_FLIP: Px = [0xd8, 0xd2, 0xc4, 255];
const CUP: Px = [0xe8, 0xe8, 0xee, 255];
const CUP_EDGE: Px = [0x78, 0x78, 0x82, 255];
const COFFEE: Px = [0x4a, 0x2e, 0x1e, 255];

/// `lean`: every row above `waist_y` is shifted down by `dy` and the top is blanked.
pub fn lean(s: &Frame, waist_y: usize, dy: usize) -> Frame {
    let mut out = Frame::empty(s.w, s.h);
    for y in 0..s.h {
        if y < waist_y {
            if y >= dy {
                let src = y - dy;
                out.px[y * s.w..(y + 1) * s.w].copy_from_slice(&s.px[src * s.w..(src + 1) * s.w]);
            }
        } else {
            out.px[y * s.w..(y + 1) * s.w].copy_from_slice(&s.px[y * s.w..(y + 1) * s.w]);
        }
    }
    out
}

fn put(s: &mut Frame, x: i32, y: i32, c: Px) {
    if x >= 0 && y >= 0 {
        s.set(x as usize, y as usize, c);
    }
}

fn fill_rect(s: &mut Frame, x0: i32, y0: i32, x1: i32, y1: i32, c: Px) {
    for y in y0..=y1 {
        for x in x0..=x1 {
            put(s, x, y, c);
        }
    }
}

fn draw_book(s: &mut Frame, facing_right: bool) {
    let cxp = if facing_right { 17 } else { 16 };
    let y = 21;
    let (l, r) = (cxp - 4, cxp + 4);
    fill_rect(s, l, y, r, y + 4, BOOK_FRAME);
    fill_rect(s, l + 1, y + 1, r - 1, y + 3, PAGE);
    for yy in (y + 1)..=(y + 3) {
        put(s, cxp, yy, SPINE);
    }
    put(s, cxp - 3, y + 2, TEXT);
    put(s, cxp - 2, y + 2, TEXT);
    put(s, cxp + 2, y + 2, TEXT);
    put(s, cxp + 3, y + 2, TEXT);
}

fn page_flip(s: &mut Frame, facing_right: bool) {
    let cxp = if facing_right { 17 } else { 16 };
    put(s, cxp - 2, 22, PAGE_FLIP);
    put(s, cxp - 3, 23, PAGE_FLIP);
}

fn draw_cup(s: &mut Frame, raise: i32) {
    let (x, y) = (20, 18 - raise);
    fill_rect(s, x, y, x + 3, y + 3, CUP);
    for xx in x..=(x + 3) {
        put(s, xx, y, CUP_EDGE);
        put(s, xx, y + 3, CUP_EDGE);
    }
    put(s, x, y + 1, CUP_EDGE);
    put(s, x + 3, y + 1, CUP_EDGE);
    put(s, x + 1, y, COFFEE);
    put(s, x + 2, y, COFFEE);
}

/// `genTyping`.
pub fn gen_typing(idle: &Frame) -> [Frame; 2] {
    [idle.clone(), lean(idle, 21, 1)]
}

/// `genReading`: a book (not for the back view) and a page flip on the second frame.
pub fn gen_reading(idle: &Frame, dir: Facing) -> [Frame; 2] {
    let mut a = idle.clone();
    let mut b = lean(idle, 21, 1);
    if dir != Facing::Up {
        let r = dir == Facing::Right;
        draw_book(&mut a, r);
        draw_book(&mut b, r);
        page_flip(&mut b, r);
    }
    [a, b]
}

/// `genCoffee`: a cup held still and then raised for a sip (not for the back view).
pub fn gen_coffee(idle: &Frame, dir: Facing) -> [Frame; 2] {
    let mut a = idle.clone();
    let mut b = lean(idle, 21, 1);
    if dir != Facing::Up {
        draw_cup(&mut a, 0);
        draw_cup(&mut b, 1);
    }
    [a, b]
}

/// `generatedSpec`: 32x32; walk 5, idle 1, typing 2, reading 2, coffee 2, all `loop`.
pub fn generated_spec() -> CharacterSpec {
    let t = |name: &str, frames: u32| Track {
        name: name.to_owned(),
        frames,
        play: Play::Loop,
    };
    CharacterSpec {
        frame_w: FRAME as u32,
        frame_h: FRAME as u32,
        tracks: vec![
            t("walk", 5),
            t("idle", 1),
            t("typing", 2),
            t("reading", 2),
            t("coffee", 2),
        ],
    }
}

/// One direction's 12 frames in track order: walk x5 (columns 1-5), idle (column 0), typing x2,
/// reading x2, coffee x2.
pub fn compose_direction(sheets: &PartSheets, sel: PartSelection, dir: Facing) -> Vec<Frame> {
    let cols = dir.cols();
    let idle = compose_frame(sheets, sel, cols[0]);
    let mut out: Vec<Frame> = cols[1..]
        .iter()
        .map(|&c| compose_frame(sheets, sel, c))
        .collect();
    out.push(idle.clone());
    out.extend(gen_typing(&idle));
    out.extend(gen_reading(&idle, dir));
    out.extend(gen_coffee(&idle, dir));
    out
}

/// A composed avatar: the pixels (no `left`: the engine mirrors right) and the fixed spec.
#[derive(Debug, Clone, PartialEq)]
pub struct Composed {
    /// Down, up and right frames; `left` is `None`.
    pub work: Work,
    /// `generatedSpec()`.
    pub spec: CharacterSpec,
}

/// `composeAvatar`.
pub fn compose_avatar(sheets: &PartSheets, sel: PartSelection) -> Composed {
    Composed {
        work: Work {
            down: compose_direction(sheets, sel, Facing::Down),
            up: compose_direction(sheets, sel, Facing::Up),
            right: compose_direction(sheets, sel, Facing::Right),
            left: None,
        },
        spec: generated_spec(),
    }
}

impl Composed {
    /// The sheet PNG a save sends (`encodeSheetPng`: left mirrored from right).
    pub fn sheet_png(&self) -> Result<Vec<u8>, String> {
        let img = crate::model::encode_sheet(&self.work, FRAME, FRAME);
        pa_media::encode_png(&img).map_err(|e| format!("Could not encode the sheet: {e}"))
    }

    /// The `X-Pixel-Sheet` header `{name:"Avatar", spec}`.
    pub fn sheet_header(&self) -> String {
        pa_net::routes::art::sheet_header(
            AVATAR_NAME,
            Some(&crate::model::spec_json(&self.spec)),
            None,
        )
    }
}

/// The animation tracks of the preview and their slot ranges in the 12-frame list.
pub const TRACKS: [(&str, &str, usize, usize); 5] = [
    ("walk", "🚶 Walk", 0, 5),
    ("idle", "🧍 Idle", 5, 1),
    ("typing", "⌨ Typing", 6, 2),
    ("reading", "📖 Reading", 8, 2),
    ("coffee", "☕ Coffee", 10, 2),
];

/// The generator's state. It is built once per process and survives closing and reopening
/// (EDITORS-75): selection, facing and track persist; the initial state is skin 0, hair 0,
/// outfit 0, facing down, track walk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Generator {
    /// The chosen parts.
    pub sel: PartSelection,
    /// The facing.
    pub facing: FacingOrLeft,
    /// The track name (`walk`, `idle`, `typing`, `reading`, `coffee`).
    pub track: String,
    /// The animation counter.
    pub anim: usize,
    /// Whether the overlay is showing.
    pub open: bool,
}

/// A facing button: `↓ → ↑ ←`; left draws right mirrored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FacingOrLeft {
    /// `↓`.
    #[default]
    Down,
    /// `→`.
    Right,
    /// `↑`.
    Up,
    /// `←`.
    Left,
}

impl FacingOrLeft {
    /// The arrow on the button.
    pub fn arrow(self) -> &'static str {
        match self {
            FacingOrLeft::Down => "↓",
            FacingOrLeft::Right => "→",
            FacingOrLeft::Up => "↑",
            FacingOrLeft::Left => "←",
        }
    }

    fn composed(self) -> (Facing, bool) {
        match self {
            FacingOrLeft::Down => (Facing::Down, false),
            FacingOrLeft::Right => (Facing::Right, false),
            FacingOrLeft::Up => (Facing::Up, false),
            FacingOrLeft::Left => (Facing::Right, true),
        }
    }
}

impl Default for Generator {
    fn default() -> Self {
        Generator {
            sel: PartSelection::default(),
            facing: FacingOrLeft::Down,
            track: "walk".to_owned(),
            anim: 0,
            open: false,
        }
    }
}

impl Generator {
    /// Opens the overlay (state is kept).
    pub fn open(&mut self) {
        self.open = true;
    }

    /// Picks a facing: the animation restarts.
    pub fn set_facing(&mut self, f: FacingOrLeft) {
        self.facing = f;
        self.anim = 0;
    }

    /// Picks a track: the animation restarts.
    pub fn set_track(&mut self, t: &str) {
        self.track = t.to_owned();
        self.anim = 0;
    }

    /// The frames of the current track for the current facing, mirrored for left (`anim %
    /// frames.length` picks one).
    pub fn current_frames(&self, sheets: &PartSheets) -> Vec<Frame> {
        let (facing, mirror) = self.facing.composed();
        let all = compose_direction(sheets, self.sel, facing);
        let (_, _, start, n) = TRACKS
            .iter()
            .find(|t| t.0 == self.track)
            .copied()
            .unwrap_or(TRACKS[0]);
        all[start..start + n]
            .iter()
            .map(|f| if mirror { f.mirrored() } else { f.clone() })
            .collect()
    }

    /// The standing thumbnail (column 0, facing down) of a swatch. `skin` of the swatch row picks
    /// hair and outfit -1; hair and outfit rows are tinted by the chosen skin.
    pub fn thumbnail(sheets: &PartSheets, sel: PartSelection) -> Frame {
        compose_frame(sheets, sel, 0)
    }

    /// The composed avatar for Save and Edit pixels.
    pub fn compose(&self, sheets: &PartSheets) -> Composed {
        compose_avatar(sheets, self.sel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundled_parts_decode_to_their_declared_size() {
        let s = PartSheets::bundled().expect("parts");
        assert_eq!((s.body.width, s.body.height), (768, 192));
        assert_eq!((s.hair.width, s.hair.height), (768, 256));
        assert_eq!((s.outfit.width, s.outfit.height), (768, 192));
    }

    #[test]
    fn an_avatar_has_twelve_frames_per_direction() {
        let s = PartSheets::bundled().expect("parts");
        let a = compose_avatar(s, PartSelection::default());
        assert_eq!(a.work.down.len(), 12);
        assert_eq!(a.work.up.len(), 12);
        assert_eq!(a.work.right.len(), 12);
        assert!(a.work.left.is_none());
        assert_eq!(a.spec.frame_count(), 12);
        assert_eq!(
            crate::model::spec_json(&a.spec),
            "{\"frame\":{\"w\":32,\"h\":32},\"tracks\":[{\"name\":\"walk\",\"frames\":5,\"play\":\"loop\"},{\"name\":\"idle\",\"frames\":1,\"play\":\"loop\"},{\"name\":\"typing\",\"frames\":2,\"play\":\"loop\"},{\"name\":\"reading\",\"frames\":2,\"play\":\"loop\"},{\"name\":\"coffee\",\"frames\":2,\"play\":\"loop\"}]}"
        );
    }
}
