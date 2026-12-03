//! `resolveCharacterSpec` (`shared/office/sprites/characterSpec.ts`): validate and normalise a
//! manifest or stored value into a CharacterSpec, filling defaults and clamping. Never fails — a
//! malformed manifest falls back to the default layout rather than breaking asset loading.

use serde_json::{Value, json};

use super::sheet_png::{MAX_CHAR_DIM, MAX_TRACK_FRAMES};

/// `COFFEE_FRAME_COUNT`.
const COFFEE_FRAMES: i64 = 2;

pub fn default_character_spec() -> Value {
    json!({
        "frame": { "w": 16, "h": 32 },
        "tracks": [
            { "name": "walk", "frames": 3, "play": "pingpong" },
            { "name": "typing", "frames": 2, "play": "loop" },
            { "name": "reading", "frames": 2, "play": "loop" },
            { "name": "coffee", "frames": COFFEE_FRAMES, "play": "loop" },
        ],
    })
}

pub fn resolve_character_spec(input: Option<&Value>) -> Value {
    let d = default_character_spec();
    let fr = input.and_then(|i| i.get("frame"));
    let clamp = |v: Option<&Value>, fallback: i64| -> i64 {
        match v.and_then(Value::as_f64).map(f64::round) {
            Some(n) if n.is_finite() && n >= 1.0 => (n as i64).min(MAX_CHAR_DIM as i64),
            _ => fallback,
        }
    };
    let frame = json!({
        "w": clamp(fr.and_then(|f| f.get("w")), 16),
        "h": clamp(fr.and_then(|f| f.get("h")), 32),
    });
    let mut tracks = d["tracks"].clone();
    if let Some(arr) = input.and_then(|i| i.get("tracks")).and_then(Value::as_array) {
        let parsed: Vec<Value> = arr
            .iter()
            .filter_map(|t| {
                let name = t.get("name")?.as_str()?.trim().to_owned();
                let frames = t.get("frames")?.as_f64()?.round();
                if name.is_empty() || !(1.0..=MAX_TRACK_FRAMES as f64).contains(&frames) {
                    return None;
                }
                let play = if t.get("play").and_then(Value::as_str) == Some("pingpong") {
                    "pingpong"
                } else {
                    "loop"
                };
                Some(json!({ "name": name, "frames": frames as i64, "play": play }))
            })
            .collect();
        if !parsed.is_empty() {
            tracks = Value::Array(parsed);
        }
    }
    json!({ "frame": frame, "tracks": tracks })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_and_falls_back() {
        assert_eq!(resolve_character_spec(None), default_character_spec());
        let s = resolve_character_spec(Some(
            &json!({"frame": {"w": 999, "h": -1}, "tracks": [{"name": " x ", "frames": 2.4}]}),
        ));
        assert_eq!(
            s,
            json!({"frame": {"w": 64, "h": 32}, "tracks": [{"name": "x", "frames": 2, "play": "loop"}]})
        );
    }
}
