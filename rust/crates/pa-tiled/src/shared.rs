//! The pieces of `shared/src` the import pipeline needs and `pa-world` does not carry yet:
//! limits from `protocol.ts` and `office/constants.ts`, `cleanName`, `parseTvScreenRect`,
//! `quarterTurnsOf`, the sheet-layout constants and the wall-edge indexing.

use pa_world::layout::TvScreenRect;
use serde_json::Value;

use crate::js;

/// `MAX_COLS`/`MAX_ROWS` (`office/constants.ts`): a zone stays at most about twice a screen,
/// raised to fit a race track.
pub const MAX_COLS: i64 = 200;
pub const MAX_ROWS: i64 = 160;
pub const TILE_SIZE: f64 = 16.0;

pub const MAX_NAME_LEN: usize = 32;
pub const MAX_TEXT_LABEL_LEN: usize = 48;
pub const MAX_TEXT_LABELS: usize = 200;
pub const MAX_PLACED_IMAGES: usize = 100;
pub const MAX_IMAGE_FOOTPRINT_TILES: f64 = 128.0;
pub const TEXT_LABEL_DEFAULT_FONT_SIZE: f64 = 8.0;
pub const TEXT_LABEL_MIN_FONT_SIZE: f64 = 6.0;
pub const TEXT_LABEL_MAX_FONT_SIZE: f64 = 32.0;
/// `TEXT_LABEL_FONT_CHOICES` values; the first is the default and is stored as absent.
pub const TEXT_LABEL_FONT_CHOICES: [&str; 4] = ["'FS Pixel Sans', monospace", "monospace", "sans-serif", "serif"];

/// `TILED_SHEET_COLUMNS` (`tiledSheetLayout.ts`): Natural plus the 64 palette swatches.
pub const TILED_SHEET_COLUMNS: u32 = 65;
/// Wall pieces 0..16 are the N/E/S/W bitmask; past that are the north-wall faces.
pub const WALL_BITMASK_COUNT: u32 = 16;

/// `tileOrientation.ts`'s flip mask.
pub const ORIENT_H: u8 = 1;
pub const ORIENT_V: u8 = 2;
pub const ORIENT_D: u8 = 4;

/// `MAX_RECT` in `tvScreen.ts`.
const MAX_TV_RECT: f64 = 4096.0;

/// `cleanName`: whitespace runs collapsed to one space, trimmed, cut to `max` UTF-16 units —
/// and a cut that would split a surrogate pair drops the whole character.
pub fn clean_name(input: Option<&Value>, max: usize) -> String {
    let Some(Value::String(s)) = input else {
        return String::new();
    };
    let mut collapsed = String::with_capacity(s.len());
    let mut in_space = false;
    for c in s.chars() {
        if js::is_space(c) {
            if !in_space {
                collapsed.push(' ');
            }
            in_space = true;
        } else {
            collapsed.push(c);
            in_space = false;
        }
    }
    let trimmed = collapsed.trim_matches(js::is_space);
    let mut out = String::new();
    let mut units = 0;
    for c in trimmed.chars() {
        units += c.len_utf16();
        if units > max {
            break;
        }
        out.push(c);
    }
    out
}

/// `clampTextLabelFontSize`.
pub fn clamp_text_label_font_size(input: Option<&Value>) -> f64 {
    let n = js::number(input);
    if !n.is_finite() {
        return TEXT_LABEL_DEFAULT_FONT_SIZE;
    }
    js::round(n).clamp(TEXT_LABEL_MIN_FONT_SIZE, TEXT_LABEL_MAX_FONT_SIZE)
}

/// `sanitizeTextLabelFontFamily`: one of the closed set, and the default reads as absent.
pub fn sanitize_text_label_font_family(input: Option<&Value>) -> Option<String> {
    let s = input?.as_str()?;
    TEXT_LABEL_FONT_CHOICES[1..]
        .iter()
        .find(|c| **c == s)
        .map(|c| (*c).to_owned())
}

/// `parseTvScreenRect`: `"x,y,w,h"` (or an object of four) in the art's pixels, whole numbers in
/// 0..=4096 with a non-empty size; anything else is `None`, meaning "the whole piece".
pub fn parse_tv_screen_rect(value: Option<&Value>) -> Option<TvScreenRect> {
    let parts: Vec<Value> = match value? {
        Value::String(s) => {
            if s.trim_matches(js::is_space).is_empty() {
                return None;
            }
            s.split(',')
                .map(|p| Value::String(p.trim_matches(js::is_space).to_owned()))
                .collect()
        }
        Value::Object(o) => ["x", "y", "w", "h"]
            .iter()
            .map(|k| o.get(*k).cloned().unwrap_or(Value::Null))
            .collect(),
        _ => return None,
    };
    if parts.len() != 4 {
        return None;
    }
    let mut nums = [0.0; 4];
    for (i, p) in parts.iter().enumerate() {
        let n = match p {
            Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
            Value::String(s) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => js::number(Some(p)),
            _ => f64::NAN,
        };
        if !(n.is_finite() && n.fract() == 0.0 && (0.0..=MAX_TV_RECT).contains(&n)) {
            return None;
        }
        nums[i] = n;
    }
    let [x, y, w, h] = nums;
    if w < 1.0 || h < 1.0 {
        return None;
    }
    Some(TvScreenRect { x, y, w, h })
}

/// `quarterTurnsOf`: a free angle as quarter turns clockwise, `None` when it is not a multiple
/// of 90 (or not finite).
pub fn quarter_turns_of(angle: f64) -> Option<u8> {
    if !angle.is_finite() {
        return None;
    }
    if angle == 0.0 {
        return Some(0);
    }
    let norm = ((angle % 360.0) + 360.0) % 360.0;
    if norm % 90.0 != 0.0 {
        return None;
    }
    Some((norm / 90.0) as u8)
}

/// `isSurfaceKind`.
pub fn is_surface_kind(v: &str) -> bool {
    matches!(v, "rough" | "boost" | "item" | "ice")
}

/// `vIndex`: the vertical edge on column boundary `c` of row `r`.
pub fn v_index(cols: i32, c: i32, r: i32) -> usize {
    (r * (cols + 1) + c) as usize
}
/// `hIndex`: the horizontal edge on row boundary `r` of column `c`.
pub fn h_index(cols: i32, c: i32, r: i32) -> usize {
    (r * cols + c) as usize
}
/// `latticeIndex`: lattice point (c, r), a (cols+1)×(rows+1) grid.
pub fn lattice_index(cols: i32, c: i32, r: i32) -> usize {
    (r * (cols + 1) + c) as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn clean_name_collapses_trims_and_cuts_whole_characters() {
        assert_eq!(clean_name(Some(&json!("  a \n\t b  ")), 32), "a b");
        assert_eq!(clean_name(Some(&json!(5)), 32), "");
        assert_eq!(clean_name(Some(&json!("ab😀")), 3), "ab");
        assert_eq!(clean_name(Some(&json!("ab😀")), 4), "ab😀");
    }

    #[test]
    fn tv_rect() {
        assert_eq!(
            parse_tv_screen_rect(Some(&json!("1, 2,3,4"))),
            Some(TvScreenRect {
                x: 1.0,
                y: 2.0,
                w: 3.0,
                h: 4.0
            })
        );
        assert_eq!(parse_tv_screen_rect(Some(&json!("1,2,0,4"))), None);
        assert_eq!(parse_tv_screen_rect(Some(&json!("1,2,3"))), None);
        assert_eq!(
            parse_tv_screen_rect(Some(&json!({"x":1,"y":"2","w":3,"h":4}))).map(|r| r.y),
            Some(2.0)
        );
        assert_eq!(parse_tv_screen_rect(Some(&json!({"x":1.5,"y":2,"w":3,"h":4}))), None);
    }

    #[test]
    fn quarter_turns() {
        assert_eq!(quarter_turns_of(0.0), Some(0));
        assert_eq!(quarter_turns_of(-90.0), Some(3));
        assert_eq!(quarter_turns_of(450.0), Some(1));
        assert_eq!(quarter_turns_of(37.0), None);
        assert_eq!(quarter_turns_of(f64::NAN), None);
    }
}
