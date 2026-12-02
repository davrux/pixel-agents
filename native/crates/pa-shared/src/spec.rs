//! `CharacterSpec` and `PetConfig` (SHAREDLOGIC-26). TS: `sprites/characterSpec.ts`.
//!
//! Two entry points with different contracts, because the TS has two:
//! - [`resolve_character_spec`] / [`resolve_pet_config`] are the TOLERANT resolvers that never
//!   fail and clamp (what the editor and the server run on user input);
//! - [`CharacterSpec::from_wire`] reads a spec exactly as the server sent it, RAW (3.27): no
//!   clamping, because a sheet whose spec claims a 70-frame track must keep the column layout the
//!   TS would honour.

use serde_json::{Value, json};
use std::sync::LazyLock;

use crate::js;

/// `MAX_CHAR_DIM`.
pub const MAX_CHAR_DIM: u32 = 64;
/// `MAX_TRACK_FRAMES`.
pub const MAX_TRACK_FRAMES: u32 = 64;
/// `MAX_SHEET_CELLS` = 4 rows x 24 frames x 64 x 64.
pub const MAX_SHEET_CELLS: u32 = 4 * 24 * 64 * 64;
/// `COFFEE_FRAME_COUNT`.
pub const COFFEE_FRAME_COUNT: u32 = 2;

/// How a track plays: `loop` wraps, `pingpong` goes there and back (`0,1,2,1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Play {
    /// 0,1,2,0,1,2...
    #[default]
    Loop,
    /// 0,1,2,1,0,1,2...
    PingPong,
}

impl Play {
    /// The wire string.
    pub fn as_str(self) -> &'static str {
        match self {
            Play::Loop => "loop",
            Play::PingPong => "pingpong",
        }
    }
}

/// A named track: how many sheet columns a pose claims. A track claims the next `frames` columns
/// in spec order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    /// Track name (`walk`, `typing`, ...); the pose it serves.
    pub name: String,
    /// Columns it claims.
    pub frames: u32,
    /// Playback order.
    pub play: Play,
}

impl Track {
    fn new(name: &str, frames: u32, play: Play) -> Track {
        Track {
            name: name.to_owned(),
            frames,
            play,
        }
    }
}

/// Resolved character spec: frame size and per-pose tracks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CharacterSpec {
    /// Frame width in px (at most 64 when resolved).
    pub frame_w: u32,
    /// Frame height in px (at most 64 when resolved).
    pub frame_h: u32,
    /// Tracks, in column order.
    pub tracks: Vec<Track>,
}

static DEFAULT_CHARACTER: LazyLock<CharacterSpec> = LazyLock::new(|| CharacterSpec {
    frame_w: 16,
    frame_h: 32,
    tracks: vec![
        Track::new("walk", 3, Play::PingPong),
        Track::new("typing", 2, Play::Loop),
        Track::new("reading", 2, Play::Loop),
        Track::new("coffee", COFFEE_FRAME_COUNT, Play::Loop),
    ],
});

static PET_SPEC: LazyLock<CharacterSpec> = LazyLock::new(|| CharacterSpec {
    frame_w: 16,
    frame_h: 16,
    tracks: vec![
        Track::new("walk", 3, Play::PingPong),
        Track::new("sit", 2, Play::Loop),
        Track::new("idle", 1, Play::Loop),
        Track::new("talk", 2, Play::Loop),
    ],
});

/// `DEFAULT_CHARACTER_SPEC`: 16x32, walk 3 pingpong, typing 2, reading 2, coffee 2 (9 columns).
pub fn default_character_spec() -> &'static CharacterSpec {
    &DEFAULT_CHARACTER
}

/// `PET_SPRITE_SPEC`: 16x16, walk 3 pingpong, sit 2, idle 1, talk 2 (8 columns).
pub fn pet_sprite_spec() -> &'static CharacterSpec {
    &PET_SPEC
}

impl CharacterSpec {
    /// `specFrameCount(spec)`: the sum of the tracks' frames.
    pub fn frame_count(&self) -> u32 {
        self.tracks.iter().map(|t| t.frames).sum()
    }

    /// The spec as the wire writes it: `{frame:{w,h}, tracks:[{name,frames,play}]}`.
    pub fn to_json(&self) -> Value {
        json!({
            "frame": { "w": self.frame_w, "h": self.frame_h },
            "tracks": self.tracks.iter().map(|t| json!({
                "name": t.name, "frames": t.frames, "play": t.play.as_str()
            })).collect::<Vec<_>>(),
        })
    }

    /// Reads a spec exactly as the server sent it (3.27, no normalisation: a 70-frame track stays
    /// 70). A shape the decoder cannot accept (no frame, no tracks, a track with no frames) gives `None`; the caller then treats the skin as having no spec
    /// (`DEFAULT_CHARACTER_SPEC`), which is a recorded deviation only for malformed input.
    pub fn from_wire(v: &Value) -> Option<CharacterSpec> {
        let frame = v.get("frame")?;
        let dim = |x: &Value| {
            let n = x.as_f64()?;
            (n.is_finite() && n >= 1.0).then(|| n.floor() as u32)
        };
        let frame_w = dim(frame.get("w")?)?;
        let frame_h = dim(frame.get("h")?)?;
        let mut tracks = Vec::new();
        for t in v.get("tracks")?.as_array()? {
            let name = t.get("name")?.as_str()?.to_owned();
            let n = t.get("frames")?.as_f64()?;
            // A track with no frame claims no column; the TS would then draw column -1 for its
            // pose. The server validates 1..=64 at save time, so this is a refusal of garbage.
            if !n.is_finite() || n < 1.0 {
                return None;
            }
            let play = match t.get("play").and_then(Value::as_str) {
                Some("pingpong") => Play::PingPong,
                _ => Play::Loop,
            };
            tracks.push(Track {
                name,
                frames: n.floor() as u32,
                play,
            });
        }
        Some(CharacterSpec {
            frame_w,
            frame_h,
            tracks,
        })
    }
}

fn prop<'a>(o: &'a Value, key: &str) -> Option<&'a Value> {
    o.as_object().and_then(|m| m.get(key))
}

fn num_of(o: &Value, key: &str) -> f64 {
    prop(o, key).map_or(f64::NAN, js::to_number)
}

/// `resolveCharacterSpec(input)`: never fails. Frame sides are rounded and clamped to 1..=64
/// (a bad value falls back to 16x32), tracks are kept only with a non-empty trimmed name and
/// 1..=64 frames, and an input with no usable track keeps the default tracks.
pub fn resolve_character_spec(raw: Option<&Value>) -> CharacterSpec {
    let empty = Value::Null;
    let obj = raw
        .filter(|v| v.is_object() || v.is_array())
        .unwrap_or(&empty);
    let clamp_dim = |v: f64, fallback: u32| {
        let n = js::math_round(v);
        if !n.is_finite() || n < 1.0 {
            fallback
        } else {
            n.min(f64::from(MAX_CHAR_DIM)) as u32
        }
    };
    let frame = prop(obj, "frame").cloned().unwrap_or(Value::Null);
    let frame_w = clamp_dim(num_of(&frame, "w"), 16);
    let frame_h = clamp_dim(num_of(&frame, "h"), 32);
    let mut tracks = default_character_spec().tracks.clone();
    if let Some(list) = prop(obj, "tracks").and_then(Value::as_array) {
        let mut parsed = Vec::new();
        for t in list {
            if !t.is_object() {
                continue;
            }
            let name = prop(t, "name")
                .and_then(Value::as_str)
                .map_or("", js::trim)
                .to_owned();
            let frames = js::math_round(num_of(t, "frames"));
            if name.is_empty()
                || !frames.is_finite()
                || frames < 1.0
                || frames > f64::from(MAX_TRACK_FRAMES)
            {
                continue;
            }
            let play = if prop(t, "play").and_then(Value::as_str) == Some("pingpong") {
                Play::PingPong
            } else {
                Play::Loop
            };
            parsed.push(Track {
                name,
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

/// The five behaviour switches of a pet. A switch is a PERMISSION, not the relation: `chase` and
/// `flee` name no quarry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PetBehaviors {
    /// Sits and rests.
    pub rest: bool,
    /// May chase its species' quarry.
    pub chase: bool,
    /// May flee its species' hunter.
    pub flee: bool,
    /// May use a drink or feed appliance (legacy name `drink`).
    pub feed_drink: bool,
    /// May talk.
    pub talk: bool,
}

/// Resolved pet spawn and behaviour config (`resolvePetConfig`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PetConfig {
    /// Anything but a literal `false` is true.
    pub active: bool,
    /// Lower bound of the lifetime window, seconds (5..=3600).
    pub min_sec: u32,
    /// Upper bound, seconds (5..=3600); swapped with `min_sec` when reversed.
    pub max_sec: u32,
    /// Max concurrent instances of this variant (1..=8).
    pub max_concurrent: u32,
    /// The switches.
    pub behaviors: PetBehaviors,
}

/// `DEFAULT_PET_CONFIG`.
pub const DEFAULT_PET_CONFIG: PetConfig = PetConfig {
    active: true,
    min_sec: 60,
    max_sec: 180,
    max_concurrent: 1,
    behaviors: PetBehaviors {
        rest: true,
        chase: true,
        flee: true,
        feed_drink: true,
        talk: true,
    },
};

impl PetConfig {
    /// The config in the wire's shape.
    pub fn to_json(self) -> Value {
        json!({
            "active": self.active, "minSec": self.min_sec, "maxSec": self.max_sec,
            "maxConcurrent": self.max_concurrent,
            "behaviors": {
                "rest": self.behaviors.rest, "chase": self.behaviors.chase,
                "flee": self.behaviors.flee, "feedDrink": self.behaviors.feed_drink,
                "talk": self.behaviors.talk,
            },
        })
    }
}

/// `resolvePetConfig(input)`. `Number(null)` is 0 (so `minSec: null` clamps to 5, not to the
/// default) and `Number(undefined)` is NaN (the default applies). `chase`, `flee` and `feedDrink`
/// also read their old spellings (`chaseCats`, `fleeDogs`, `drink`) so a stored animal keeps its
/// settings.
pub fn resolve_pet_config(raw: Option<&Value>) -> PetConfig {
    let empty = Value::Null;
    let o = raw
        .filter(|v| v.is_object() || v.is_array())
        .unwrap_or(&empty);
    let clamp_sec = |v: f64, d: u32| {
        let n = js::math_round(v);
        if n.is_finite() {
            n.clamp(5.0, 3600.0) as u32
        } else {
            d
        }
    };
    let mut min = clamp_sec(num_of(o, "minSec"), 60);
    let mut max = clamp_sec(num_of(o, "maxSec"), 180);
    if min > max {
        std::mem::swap(&mut min, &mut max);
    }
    let mc = js::math_round(num_of(o, "maxConcurrent"));
    let max_concurrent = if mc.is_finite() {
        mc.clamp(1.0, 8.0) as u32
    } else {
        1
    };
    let b = prop(o, "behaviors")
        .filter(|v| v.is_object())
        .unwrap_or(&empty);
    let boolean = |key: &str| prop(b, key).and_then(Value::as_bool);
    PetConfig {
        active: prop(o, "active").and_then(Value::as_bool) != Some(false),
        min_sec: min,
        max_sec: max,
        max_concurrent,
        behaviors: PetBehaviors {
            rest: boolean("rest").unwrap_or(true),
            chase: boolean("chase")
                .or_else(|| boolean("chaseCats"))
                .unwrap_or(true),
            flee: boolean("flee")
                .or_else(|| boolean("fleeDogs"))
                .unwrap_or(true),
            feed_drink: boolean("feedDrink")
                .or_else(|| boolean("drink"))
                .unwrap_or(true),
            talk: boolean("talk").unwrap_or(true),
        },
    }
}

/// `specFrameCount(spec)`.
pub fn spec_frame_count(spec: &CharacterSpec) -> u32 {
    spec.frame_count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_have_the_documented_columns() {
        assert_eq!(default_character_spec().frame_count(), 9);
        assert_eq!(pet_sprite_spec().frame_count(), 8);
    }

    #[test]
    fn pet_config_golden_vectors() {
        let v = json!({"minSec":500,"maxSec":2,"maxConcurrent":99,"behaviors":{"chaseCats":false,"drink":false,"flee":"no"}});
        assert_eq!(
            resolve_pet_config(Some(&v)).to_json(),
            json!({"active":true,"minSec":5,"maxSec":500,"maxConcurrent":8,
                   "behaviors":{"rest":true,"chase":false,"flee":true,"feedDrink":false,"talk":true}})
        );
        assert_eq!(resolve_pet_config(None), DEFAULT_PET_CONFIG);
        let v = json!({"minSec":"x","active":false,"maxConcurrent":0});
        let c = resolve_pet_config(Some(&v));
        assert!(!c.active && c.max_concurrent == 1 && c.min_sec == 60);
    }

    #[test]
    fn character_spec_golden_vector() {
        let v = json!({"frame":{"w":100,"h":0},"tracks":[{"name":" walk ","frames":70},
            {"name":"a","frames":2.6,"play":"pingpong"},{"name":"","frames":2},5]});
        let s = resolve_character_spec(Some(&v));
        assert_eq!(
            s.to_json(),
            json!({"frame":{"w":64,"h":32},"tracks":[{"name":"a","frames":3,"play":"pingpong"}]})
        );
    }

    #[test]
    fn wire_spec_is_read_raw() {
        let v =
            json!({"frame":{"w":16,"h":32},"tracks":[{"name":"walk","frames":70,"play":"loop"}]});
        let s = CharacterSpec::from_wire(&v).unwrap();
        assert_eq!(s.tracks[0].frames, 70);
        assert!(CharacterSpec::from_wire(&json!({"frame":{"w":16,"h":32}})).is_none());
        assert!(CharacterSpec::from_wire(&json!("x")).is_none());
        let zero = json!({"frame":{"w":16,"h":32},"tracks":[{"name":"walk","frames":0}]});
        assert!(
            CharacterSpec::from_wire(&zero).is_none(),
            "a zero-frame track would index column -1"
        );
    }
}
