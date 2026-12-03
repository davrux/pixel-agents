//! Validation of the metadata saved beside a sheet — a port of the parts of
//! `server/src/art/characterDataGuard.ts` this server needs (`validSheetMeta` and its helpers).
//! `validCharacterData` (one hex string per pixel) is not ported: nothing here accepts pixels,
//! both save routes take a PNG.

use serde_json::Value;

use crate::text::{MAX_NAME_LEN, clean_name};

const MAX_DIM: i64 = 64;
const MAX_FRAMES: i64 = 64;

fn int_in(v: Option<&Value>, lo: i64, hi: i64) -> bool {
    v.and_then(Value::as_i64).is_some_and(|n| (lo..=hi).contains(&n)) && v.is_some_and(|v| !v.is_f64())
}

/// Printable ASCII, 1..=32.
pub fn valid_sheet_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= MAX_NAME_LEN && name.bytes().all(|b| (0x20..=0x7e).contains(&b))
}

/// A spec: sane frame size and non-empty tracks whose frame counts sum to `n` — the load-bearing
/// rule, since a track list that claims more frames than the sheet has reads a missing column.
pub fn valid_character_spec(spec: &Value, n: i64) -> bool {
    let Some(fr) = spec.get("frame") else { return false };
    if !int_in(fr.get("w"), 1, MAX_DIM) || !int_in(fr.get("h"), 1, MAX_DIM) {
        return false;
    }
    let Some(tracks) = spec.get("tracks").and_then(Value::as_array).filter(|t| !t.is_empty()) else {
        return false;
    };
    let mut sum = 0;
    for t in tracks {
        let name_ok = t
            .get("name")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty() && s.encode_utf16().count() <= 32);
        if !name_ok || !int_in(t.get("frames"), 1, MAX_FRAMES) {
            return false;
        }
        if !matches!(t.get("play").and_then(Value::as_str), Some("loop" | "pingpong")) {
            return false;
        }
        sum += t["frames"].as_i64().unwrap_or(0);
    }
    sum == n
}

/// A pet spawn config: active flag, interval 5..=3600 s, cap 1..=8, boolean switches (both the
/// current names and the ones a pet saved before the rename carries).
pub fn valid_pet_config(c: &Value) -> bool {
    if !c.is_object() || !c.get("active").is_some_and(Value::is_boolean) {
        return false;
    }
    if !int_in(c.get("minSec"), 5, 3600) || !int_in(c.get("maxSec"), 5, 3600) {
        return false;
    }
    if c["minSec"].as_i64() > c["maxSec"].as_i64() {
        return false;
    }
    if !int_in(c.get("maxConcurrent"), 1, 8) {
        return false;
    }
    match c.get("behaviors") {
        None => true,
        Some(Value::Object(b)) => [
            "rest",
            "chase",
            "flee",
            "feedDrink",
            "talk",
            "chaseCats",
            "fleeDogs",
            "drink",
        ]
        .iter()
        .all(|k| b.get(*k).is_none_or(Value::is_boolean)),
        Some(_) => false,
    }
}

/// `validSheetMeta`: the name is cleaned IN PLACE (persisted on save), then checked.
pub fn valid_sheet_meta(meta: &mut Value, frames: i64) -> bool {
    let Some(name) = meta
        .get("name")
        .and_then(Value::as_str)
        .map(|s| clean_name(s, MAX_NAME_LEN))
    else {
        return false;
    };
    meta["name"] = Value::String(name.clone());
    if !valid_sheet_name(&name) {
        return false;
    }
    if let Some(spec) = meta.get("spec")
        && !valid_character_spec(spec, frames)
    {
        return false;
    }
    if let Some(pc) = meta.get("petConfig")
        && !valid_pet_config(pc)
    {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn spec_sum_rule() {
        let spec = json!({"frame": {"w": 16, "h": 32}, "tracks": [
            {"name": "walk", "frames": 3, "play": "pingpong"}, {"name": "typing", "frames": 2, "play": "loop"}]});
        assert!(valid_character_spec(&spec, 5));
        assert!(!valid_character_spec(&spec, 6));
        let bad = json!({"frame": {"w": 65, "h": 32}, "tracks": [{"name": "walk", "frames": 1, "play": "loop"}]});
        assert!(!valid_character_spec(&bad, 1));
        let frac = json!({"frame": {"w": 16.5, "h": 32}, "tracks": [{"name": "walk", "frames": 1, "play": "loop"}]});
        assert!(!valid_character_spec(&frac, 1));
    }

    #[test]
    fn pet_config_bounds() {
        let ok = json!({"active": true, "minSec": 60, "maxSec": 180, "maxConcurrent": 1, "behaviors": {"chase": false, "chaseCats": true}});
        assert!(valid_pet_config(&ok));
        assert!(!valid_pet_config(
            &json!({"active": true, "minSec": 200, "maxSec": 180, "maxConcurrent": 1})
        ));
        assert!(!valid_pet_config(
            &json!({"active": true, "minSec": 60, "maxSec": 180, "maxConcurrent": 9})
        ));
        assert!(!valid_pet_config(
            &json!({"active": true, "minSec": 60, "maxSec": 180, "maxConcurrent": 1, "behaviors": {"talk": 1}})
        ));
    }

    #[test]
    fn meta_name_is_cleaned_in_place() {
        let mut m = json!({"name": "  Nora   the  Great "});
        assert!(valid_sheet_meta(&mut m, 7));
        assert_eq!(m["name"], "Nora the Great");
        assert!(!valid_sheet_meta(&mut json!({"name": "\u{1F600}"}), 7));
        assert!(!valid_sheet_meta(&mut json!({"name": 3}), 7));
    }
}
