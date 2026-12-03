//! `shared/src/office/sprites/characterSpec.ts`: a body's frame size and per-pose tracks, and a
//! pet variant's spawn + behaviour config. Track-driven: a track says how many frames and in what
//! order, never how fast (that is `pose_cadence`).

use crate::constants::COFFEE_FRAME_COUNT;

pub const MAX_CHAR_DIM: u32 = 64;
pub const MAX_TRACK_FRAMES: u32 = 64;
pub const MAX_SHEET_CELLS: u32 = 4 * 24 * MAX_CHAR_DIM * MAX_CHAR_DIM;

/// `TrackPlay`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackPlay {
    Loop,
    Pingpong,
}

/// `CharacterTrack`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CharacterTrack {
    pub name: String,
    pub frames: u32,
    pub play: TrackPlay,
}

/// `CharacterSpec`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CharacterSpec {
    pub frame_w: u32,
    pub frame_h: u32,
    pub tracks: Vec<CharacterTrack>,
}

fn track(name: &str, frames: u32, play: TrackPlay) -> CharacterTrack {
    CharacterTrack {
        name: name.to_owned(),
        frames,
        play,
    }
}

/// `DEFAULT_CHARACTER_SPEC`: 16×32; walk 0-2, typing 3-4, reading 5-6, coffee declared with no
/// frames drawn (the ☕ marker is what you see).
pub fn default_character_spec() -> CharacterSpec {
    CharacterSpec {
        frame_w: 16,
        frame_h: 32,
        tracks: vec![
            track("walk", 3, TrackPlay::Pingpong),
            track("typing", 2, TrackPlay::Loop),
            track("reading", 2, TrackPlay::Loop),
            track("coffee", COFFEE_FRAME_COUNT, TrackPlay::Loop),
        ],
    }
}

/// `PET_SPRITE_SPEC`: 16×16; walk 0-2, sit 3-4, idle 5, talk 6-7.
pub fn pet_sprite_spec() -> CharacterSpec {
    CharacterSpec {
        frame_w: 16,
        frame_h: 16,
        tracks: vec![
            track("walk", 3, TrackPlay::Pingpong),
            track("sit", 2, TrackPlay::Loop),
            track("idle", 1, TrackPlay::Loop),
            track("talk", 2, TrackPlay::Loop),
        ],
    }
}

/// `PetBehaviors`: per-variant PERMISSIONS to act on the species relation, not the relation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PetBehaviors {
    pub rest: bool,
    pub chase: bool,
    pub flee: bool,
    /// Was `drink` — a pet never could use a coffee machine.
    pub feed_drink: bool,
    pub talk: bool,
}

/// `PetConfig`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PetConfig {
    pub active: bool,
    pub min_sec: f64,
    pub max_sec: f64,
    pub max_concurrent: u32,
    pub behaviors: PetBehaviors,
}

pub const DEFAULT_PET_BEHAVIORS: PetBehaviors = PetBehaviors {
    rest: true,
    chase: true,
    flee: true,
    feed_drink: true,
    talk: true,
};

pub const DEFAULT_PET_CONFIG: PetConfig = PetConfig {
    active: true,
    min_sec: 60.0,
    max_sec: 180.0,
    max_concurrent: 1,
    behaviors: DEFAULT_PET_BEHAVIORS,
};

const PET_MIN_INTERVAL: f64 = 5.0;
const PET_MAX_INTERVAL: f64 = 3600.0;
const PET_MAX_CONCURRENT: f64 = 8.0;

/// `Number(v)`; an absent field is `undefined`, which is NaN.
fn js_num(v: Option<&serde_json::Value>) -> f64 {
    v.map_or(f64::NAN, crate::protocol::js_to_number)
}

/// `resolvePetConfig`: defaults, clamps, and the old switch names (`chaseCats`, `fleeDogs`,
/// `drink`) read as fallbacks so a stored animal keeps its settings.
pub fn resolve_pet_config(input: Option<&serde_json::Value>) -> PetConfig {
    let empty = serde_json::Map::new();
    let o = input.and_then(|v| v.as_object()).unwrap_or(&empty);
    let clamp_sec = |v: Option<&serde_json::Value>, d: f64| {
        let n = crate::tile_orientation::js_round(js_num(v));
        if n.is_finite() {
            n.clamp(PET_MIN_INTERVAL, PET_MAX_INTERVAL)
        } else {
            d
        }
    };
    let mut min_sec = clamp_sec(o.get("minSec"), DEFAULT_PET_CONFIG.min_sec);
    let mut max_sec = clamp_sec(o.get("maxSec"), DEFAULT_PET_CONFIG.max_sec);
    if min_sec > max_sec {
        std::mem::swap(&mut min_sec, &mut max_sec);
    }
    let mc = crate::tile_orientation::js_round(js_num(o.get("maxConcurrent")));
    let b = o.get("behaviors").and_then(|v| v.as_object()).unwrap_or(&empty);
    let bool_of = |k: &str| b.get(k).and_then(|v| v.as_bool());
    PetConfig {
        active: o.get("active") != Some(&serde_json::Value::Bool(false)),
        min_sec,
        max_sec,
        max_concurrent: if mc.is_finite() {
            mc.clamp(1.0, PET_MAX_CONCURRENT) as u32
        } else {
            DEFAULT_PET_CONFIG.max_concurrent
        },
        behaviors: PetBehaviors {
            rest: bool_of("rest").unwrap_or(true),
            chase: bool_of("chase").or_else(|| bool_of("chaseCats")).unwrap_or(true),
            flee: bool_of("flee").or_else(|| bool_of("fleeDogs")).unwrap_or(true),
            feed_drink: bool_of("feedDrink").or_else(|| bool_of("drink")).unwrap_or(true),
            talk: bool_of("talk").unwrap_or(true),
        },
    }
}

/// `resolveCharacterSpec`: frame size clamped to 1..=64, tracks validated; nonsense → default.
pub fn resolve_character_spec(input: Option<&serde_json::Value>) -> CharacterSpec {
    let def = default_character_spec();
    let empty = serde_json::Map::new();
    let obj = input.and_then(|v| v.as_object()).unwrap_or(&empty);
    let fr = obj.get("frame").and_then(|v| v.as_object());
    let clamp_dim = |v: Option<&serde_json::Value>, fallback: u32| {
        let n = crate::tile_orientation::js_round(js_num(v));
        if !n.is_finite() || n < 1.0 {
            fallback
        } else {
            (n as u32).min(MAX_CHAR_DIM)
        }
    };
    let frame_w = clamp_dim(fr.and_then(|f| f.get("w")), def.frame_w);
    let frame_h = clamp_dim(fr.and_then(|f| f.get("h")), def.frame_h);
    let mut tracks = def.tracks;
    if let Some(list) = obj.get("tracks").and_then(|v| v.as_array()) {
        let mut parsed = Vec::new();
        for t in list {
            let Some(tt) = t.as_object() else { continue };
            let name = tt
                .get("name")
                .and_then(|v| v.as_str())
                .map(crate::protocol::js_trim)
                .unwrap_or("");
            let frames = crate::tile_orientation::js_round(js_num(tt.get("frames")));
            if name.is_empty() || !frames.is_finite() || frames < 1.0 || frames > MAX_TRACK_FRAMES as f64 {
                continue;
            }
            let play = if tt.get("play").and_then(|v| v.as_str()) == Some("pingpong") {
                TrackPlay::Pingpong
            } else {
                TrackPlay::Loop
            };
            parsed.push(CharacterTrack {
                name: name.to_owned(),
                frames: frames as u32,
                play,
            });
        }
        if !parsed.is_empty() {
            tracks = parsed;
        }
    }
    CharacterSpec {
        frame_w,
        frame_h,
        tracks,
    }
}

/// `specFrameCount`.
pub fn spec_frame_count(spec: &CharacterSpec) -> u32 {
    spec.tracks.iter().map(|t| t.frames).sum()
}

#[cfg(test)]
mod js_coercion_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn js_num_is_javascript_number() {
        assert_eq!(js_num(Some(&json!([12]))), 12.0);
        assert_eq!(js_num(Some(&json!(["7"]))), 7.0);
        assert_eq!(js_num(Some(&json!([[3]]))), 3.0);
        assert_eq!(js_num(Some(&json!([]))), 0.0);
        assert_eq!(js_num(Some(&json!([null]))), 0.0);
        assert!(js_num(Some(&json!([1, 2]))).is_nan());
        assert!(js_num(Some(&json!([true]))).is_nan());
        assert_eq!(js_num(Some(&json!(""))), 0.0);
        assert_eq!(js_num(Some(&json!(" \u{feff}\t"))), 0.0);
        assert_eq!(js_num(Some(&json!("\u{feff}24\u{feff}"))), 24.0);
        assert!(js_num(Some(&json!({}))).is_nan());
        assert!(js_num(None).is_nan());
        assert_eq!(js_num(Some(&json!(null))), 0.0);
    }

    #[test]
    fn spec_reads_arrays_and_blank_strings_like_javascript() {
        let s = resolve_character_spec(Some(&json!({ "frame": { "w": [24], "h": "" } })));
        assert_eq!(s.frame_w, 24);
        // `Number("")` is 0, which is below 1, so the default stays.
        assert_eq!(s.frame_h, default_character_spec().frame_h);
    }

    #[test]
    fn spec_trims_track_names_with_the_javascript_set() {
        let s = resolve_character_spec(Some(&json!({
            "tracks": [ { "name": "\u{feff}walk\u{feff}", "frames": [3] }, { "name": "\u{feff}", "frames": 2 } ]
        })));
        assert_eq!(s.tracks.len(), 1);
        assert_eq!(s.tracks[0].name, "walk");
        assert_eq!(s.tracks[0].frames, 3);
        // NEL is not JavaScript whitespace: a name made of it is kept, untrimmed.
        let s = resolve_character_spec(Some(&json!({ "tracks": [ { "name": "\u{85}", "frames": 1 } ] })));
        assert_eq!(s.tracks[0].name, "\u{85}");
    }
}
