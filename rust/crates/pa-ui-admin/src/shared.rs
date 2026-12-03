//! The pure parts of `shared/src/office` this crate needs: character specs and pet configs
//! (`sprites/characterSpec.ts`), the editor's preview cadence (`poseCadence.ts`), the species
//! relation (`types.ts` `CHASES`) and the television numbers (`tvScreen.ts`), plus the handful of
//! JavaScript semantics (`Number()`, `Math.round`, `trim`, UTF-16 lengths) they are defined in.
//!
//! The rules themselves come from `pa-sim` (the port of `shared/`), so there is one
//! implementation; this module only adapts its types to the editor's (a pet interval is a whole
//! number of seconds here) and adds the client-only parts (`fitFrame`, `thinFrames`).
//! Golden-tested against the TypeScript (`tests/shared_golden.rs`).

use serde_json::Value;

// ---- JavaScript semantics ----------------------------------------------------------------------

/// `Math.round`: nearest integer, halves toward +infinity.
pub fn js_round(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    (x + 0.5).floor()
}

/// The ECMAScript WhiteSpace + LineTerminator set (`String.prototype.trim`).
pub fn is_js_ws(c: char) -> bool {
    matches!(
        c,
        '\u{9}' | '\u{a}' | '\u{b}' | '\u{c}' | '\u{d}' | '\u{20}' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

/// `String.prototype.trim`.
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_ws)
}

/// `s.length` in JavaScript: UTF-16 code units.
pub fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// `s.slice(0, n)` in UTF-16 units; a surrogate pair cut in half is dropped whole.
pub fn truncate_utf16(s: &str, n: usize) -> &str {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > n {
            return &s[..i];
        }
    }
    s
}

/// `Number(string)`.
pub fn js_number_str(s: &str) -> f64 {
    let t = js_trim(s);
    if t.is_empty() {
        return 0.0;
    }
    let radix = |p: &str, r: u32| {
        if p.is_empty() {
            return f64::NAN;
        }
        u64::from_str_radix(p, r).map(|v| v as f64).unwrap_or(f64::NAN)
    };
    if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        return radix(h, 16);
    }
    if let Some(o) = t.strip_prefix("0o").or_else(|| t.strip_prefix("0O")) {
        return radix(o, 8);
    }
    if let Some(b) = t.strip_prefix("0b").or_else(|| t.strip_prefix("0B")) {
        return radix(b, 2);
    }
    match t {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    if t.bytes()
        .any(|b| !(b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-')))
    {
        return f64::NAN;
    }
    t.parse().unwrap_or(f64::NAN)
}

/// `Number(value)` for a JSON value (`undefined` is `None`).
pub fn js_number(v: Option<&Value>) -> f64 {
    match v {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => js_number_str(s),
        Some(Value::Array(a)) => match a.as_slice() {
            [] => 0.0,
            [one] if !one.is_array() && !one.is_object() => match one {
                Value::Null => 0.0,
                Value::String(s) => js_number_str(s),
                Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
                // `Number([true])` is `Number("true")`.
                _ => f64::NAN,
            },
            _ => f64::NAN,
        },
        Some(Value::Object(_)) => f64::NAN,
    }
}

/// `Number(v) || fallback` as the editor's inputs write it.
pub fn number_or(text: &str, fallback: f64) -> f64 {
    let n = js_number_str(text);
    if n == 0.0 || n.is_nan() { fallback } else { n }
}

// ---- character specs ---------------------------------------------------------------------------

pub const MAX_CHAR_DIM: u32 = 64;
pub const MAX_TRACK_FRAMES: u32 = 64;
pub const MAX_SHEET_CELLS: u64 = 4 * 24 * 64 * 64;

/// `TrackPlay`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Play {
    #[default]
    Loop,
    PingPong,
}

impl Play {
    pub fn as_str(self) -> &'static str {
        match self {
            Play::Loop => "loop",
            Play::PingPong => "pingpong",
        }
    }
}

/// `CharacterTrack`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Track {
    pub name: String,
    pub frames: u32,
    pub play: Play,
}

impl Track {
    pub fn new(name: &str, frames: u32, play: Play) -> Track {
        Track {
            name: name.to_owned(),
            frames,
            play,
        }
    }
}

/// `CharacterSpec`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CharacterSpec {
    pub frame_w: u32,
    pub frame_h: u32,
    pub tracks: Vec<Track>,
}

impl CharacterSpec {
    /// `JSON.stringify(spec)` (key order frame{w,h}, tracks[{name,frames,play}]).
    pub fn to_json(&self) -> Value {
        serde_json::json!({
            "frame": { "w": self.frame_w, "h": self.frame_h },
            "tracks": self.tracks.iter().map(|t| serde_json::json!({
                "name": t.name, "frames": t.frames, "play": t.play.as_str()
            })).collect::<Vec<_>>(),
        })
    }
}

/// `DEFAULT_CHARACTER_SPEC`.
pub fn default_character_spec() -> CharacterSpec {
    CharacterSpec {
        frame_w: 16,
        frame_h: 32,
        tracks: vec![
            Track::new("walk", 3, Play::PingPong),
            Track::new("typing", 2, Play::Loop),
            Track::new("reading", 2, Play::Loop),
            Track::new("coffee", 2, Play::Loop),
        ],
    }
}

/// `resolveCharacterSpec`: never fails; nonsense falls back to the default.
pub fn resolve_character_spec(input: Option<&Value>) -> CharacterSpec {
    let s = pa_sim::sprites::character_spec::resolve_character_spec(input);
    CharacterSpec {
        frame_w: s.frame_w,
        frame_h: s.frame_h,
        // pa-sim trims with Rust's whitespace set; JavaScript's also strips U+FEFF (reported).
        tracks: s
            .tracks
            .into_iter()
            .filter(|t| !js_trim(&t.name).is_empty())
            .map(|t| Track {
                name: js_trim(&t.name).to_owned(),
                frames: t.frames,
                play: match t.play {
                    pa_sim::sprites::character_spec::TrackPlay::Pingpong => Play::PingPong,
                    pa_sim::sprites::character_spec::TrackPlay::Loop => Play::Loop,
                },
            })
            .collect(),
    }
}

/// `specFrameCount`.
pub fn spec_frame_count(spec: &CharacterSpec) -> u32 {
    spec.tracks.iter().map(|t| t.frames).sum()
}

// ---- pet config --------------------------------------------------------------------------------

/// `PetBehaviors`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PetBehaviors {
    pub rest: bool,
    pub chase: bool,
    pub flee: bool,
    pub feed_drink: bool,
    pub talk: bool,
}

/// `PetConfig`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PetConfig {
    pub active: bool,
    pub min_sec: u32,
    pub max_sec: u32,
    pub max_concurrent: u32,
    pub behaviors: PetBehaviors,
}

impl PetConfig {
    /// `JSON.stringify(petConfig)` in the TypeScript's key order.
    pub fn to_json(&self) -> Value {
        let b = &self.behaviors;
        serde_json::json!({
            "active": self.active, "minSec": self.min_sec, "maxSec": self.max_sec,
            "maxConcurrent": self.max_concurrent,
            "behaviors": { "rest": b.rest, "chase": b.chase, "flee": b.flee, "feedDrink": b.feed_drink, "talk": b.talk },
        })
    }
}

/// `resolvePetConfig`.
pub fn resolve_pet_config(input: Option<&Value>) -> PetConfig {
    let p = pa_sim::sprites::character_spec::resolve_pet_config(input);
    let b = p.behaviors;
    PetConfig {
        active: p.active,
        min_sec: p.min_sec as u32,
        max_sec: p.max_sec as u32,
        max_concurrent: p.max_concurrent,
        behaviors: PetBehaviors {
            rest: b.rest,
            chase: b.chase,
            flee: b.flee,
            feed_drink: b.feed_drink,
            talk: b.talk,
        },
    }
}

// ---- pose cadence ------------------------------------------------------------------------------

/// Which cadence table a body uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoseKind {
    Character,
    Pet,
}

fn sim_kind(kind: PoseKind) -> pa_sim::pose_cadence::PoseKind {
    match kind {
        PoseKind::Character => pa_sim::pose_cadence::PoseKind::Character,
        PoseKind::Pet => pa_sim::pose_cadence::PoseKind::Pet,
    }
}

pub use pa_sim::pose_cadence::{PREVIEW_FALLBACK_FRAME_MS, PREVIEW_SLOWDOWN};

/// `poseFrameMs`.
pub fn pose_frame_ms(pose: &str, kind: PoseKind) -> f64 {
    pa_sim::pose_cadence::pose_frame_ms(pose, sim_kind(kind))
}

/// `previewFrameMs`: the editor's cadence — the world's, a fallback for a pose the world holds
/// still, and the walk slowed by [`PREVIEW_SLOWDOWN`]. Only an editor may use this.
pub fn preview_frame_ms(pose: &str, kind: PoseKind) -> f64 {
    pa_sim::pose_cadence::preview_frame_ms(pose, sim_kind(kind))
}

// ---- species -----------------------------------------------------------------------------------

/// `PetKind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PetKind {
    Dog,
    Cat,
    Bird,
}

impl PetKind {
    pub const ALL: [PetKind; 3] = [PetKind::Dog, PetKind::Cat, PetKind::Bird];

    pub fn as_str(self) -> &'static str {
        match self {
            PetKind::Dog => "dog",
            PetKind::Cat => "cat",
            PetKind::Bird => "bird",
        }
    }

    pub fn parse(s: &str) -> Option<PetKind> {
        PetKind::ALL.into_iter().find(|k| k.as_str() == s)
    }

    fn sim(self) -> pa_sim::types::PetKind {
        match self {
            PetKind::Dog => pa_sim::types::PetKind::Dog,
            PetKind::Cat => pa_sim::types::PetKind::Cat,
            PetKind::Bird => pa_sim::types::PetKind::Bird,
        }
    }

    fn from_sim(k: pa_sim::types::PetKind) -> PetKind {
        PetKind::parse(k.as_str()).unwrap_or(PetKind::Dog)
    }

    /// The kinds this one hunts (`CHASES`).
    pub fn hunts(self) -> Vec<PetKind> {
        pa_sim::types::hunts(self.sim(), &pa_sim::types::CHASES)
            .iter()
            .map(|k| PetKind::from_sim(*k))
            .collect()
    }

    /// `fleesFrom`: every kind that hunts this one and that this one does not hunt back.
    pub fn flees_from(self) -> Vec<PetKind> {
        pa_sim::types::flees_from(self.sim(), &pa_sim::types::CHASES)
            .into_iter()
            .map(PetKind::from_sim)
            .collect()
    }
}

// ---- television ----------------------------------------------------------------------------------

pub const TV_MAX_FRAME_W: u32 = 128;
pub const TV_MAX_FRAME_H: u32 = 96;
pub const TV_MAX_FRAMES: usize = 48;
pub const TV_UPLOAD_HEADER: &str = "x-pixel-tv";

/// `tvFrameDelay`.
pub fn tv_frame_delay(ms: f64) -> u32 {
    pa_sim::tv_screen::tv_frame_delay(ms)
}

/// `tvGrid`: `(cols, rows, width, height)`.
pub fn tv_grid(frame_w: u32, frame_h: u32, frames: usize) -> (u32, u32, u32, u32) {
    pa_sim::tv_screen::tv_grid(frame_w, frame_h, frames as u32)
}

/// `tvFrameRect`: `(x, y)` of frame `i`.
pub fn tv_frame_rect(i: usize, frame_w: u32, frame_h: u32, cols: u32) -> (u32, u32) {
    pa_sim::tv_screen::tv_frame_rect(i as u32, frame_w, frame_h, cols.max(1))
}

/// `fitFrame` (`tvPicture.ts`): inside 128×96, aspect kept, never scaled up.
pub fn fit_frame(w: u32, h: u32) -> (u32, u32) {
    let s = 1f64
        .min(f64::from(TV_MAX_FRAME_W) / f64::from(w))
        .min(f64::from(TV_MAX_FRAME_H) / f64::from(h));
    (
        js_round(f64::from(w) * s).max(1.0) as u32,
        js_round(f64::from(h) * s).max(1.0) as u32,
    )
}

/// `thinFrames(delays, max)`: which source frames to keep and the delay each lasts (summed over
/// the frames it stands in for, capped at 65 535).
pub fn thin_frames(delays: &[f64], max: usize) -> (Vec<usize>, Vec<u32>) {
    let n = delays.len();
    if n <= max {
        return ((0..n).collect(), delays.iter().map(|&d| tv_frame_delay(d)).collect());
    }
    let keep: Vec<usize> = (0..max).map(|k| k * n / max).collect();
    let out = keep
        .iter()
        .enumerate()
        .map(|(k, &start)| {
            let end = keep.get(k + 1).copied().unwrap_or(n);
            let sum: u64 = (start..end).map(|i| u64::from(tv_frame_delay(delays[i]))).sum();
            sum.min(65_535) as u32
        })
        .collect();
    (keep, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding_and_numbers() {
        assert_eq!(js_round(2.5), 3.0);
        assert_eq!(js_round(-2.5), -2.0);
        assert_eq!(js_number_str(""), 0.0);
        assert_eq!(js_number_str(" 12 "), 12.0);
        assert!(js_number_str("12px").is_nan());
        assert_eq!(js_number_str("1e2"), 100.0);
        assert_eq!(number_or("0", 7.0), 7.0);
    }

    #[test]
    fn species_ring() {
        assert_eq!(PetKind::Dog.hunts(), vec![PetKind::Cat]);
        assert_eq!(PetKind::Dog.flees_from(), vec![PetKind::Bird]);
    }

    #[test]
    fn cadence() {
        assert_eq!(preview_frame_ms("walk", PoseKind::Character), 150.0);
        assert_eq!(preview_frame_ms("idle", PoseKind::Character), 250.0);
        assert_eq!(preview_frame_ms("walk", PoseKind::Pet), 240.0);
    }
}
