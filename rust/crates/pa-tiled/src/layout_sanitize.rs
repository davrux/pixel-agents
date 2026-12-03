//! Content checks applied to a layout right before it is persisted — port of
//! `server/src/layoutSanitize.ts`.
//!
//! Every write path runs these (a live save and the Tiled import alike), so a saved layout means
//! the same thing wherever it came from. They work on the JSON VALUE, as the TypeScript does on a
//! loose record: an untrusted payload loses its malformed entries instead of failing whole, and
//! [`sanitize_layout`] wraps them for a typed [`Layout`].
//!
//! Each list is a WHITELIST — a field it does not name is silently dropped on every write path,
//! which is how a map's pictures once vanished (`src`) and how every race gate did.

use pa_world::layout::Layout;
use serde_json::{Map, Value, json};

use crate::{js, shared};

const MAX_IFRAME_URL_LEN: usize = 500;
/// A gate number or a grid position: a whole number in 0..=255.
const MAX_RACE_INDEX: f64 = 255.0;

fn race_index(raw: Option<&Value>) -> f64 {
    js::number_or_zero(raw).floor().clamp(0.0, MAX_RACE_INDEX)
}

/// A number as JSON: whole values as integers, so the typed layout (`u32` gates, `i32` cells)
/// reads them back — JavaScript has one number type and writes `11`, not `11.0`.
fn num(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9.0e15 {
        json!(n as i64)
    } else {
        json!(n)
    }
}

fn is_number(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::Number(_)))
}

/// `sanitizeLayoutTexts`: cap the free-text labels in count, length, size and font.
pub fn sanitize_layout_texts(layout: &mut Map<String, Value>) {
    let Some(Value::Array(texts)) = layout.get("texts") else {
        return;
    };
    let mut clean: Vec<Value> = Vec::new();
    for t in texts {
        if clean.len() >= shared::MAX_TEXT_LABELS {
            break;
        }
        let Some(rec) = t.as_object() else { continue };
        if !rec.get("uid").is_some_and(Value::is_string) || !is_number(rec.get("x")) || !is_number(rec.get("y")) {
            continue;
        }
        let text = shared::clean_name(rec.get("text"), shared::MAX_TEXT_LABEL_LEN);
        if text.is_empty() {
            continue;
        }
        let mut entry = Map::new();
        entry.insert("uid".into(), rec["uid"].clone());
        entry.insert("x".into(), rec["x"].clone());
        entry.insert("y".into(), rec["y"].clone());
        entry.insert("text".into(), json!(text));
        if rec.contains_key("fontSize") {
            let size = shared::clamp_text_label_font_size(rec.get("fontSize"));
            if size != shared::TEXT_LABEL_DEFAULT_FONT_SIZE {
                entry.insert("fontSize".into(), num(size));
            }
        }
        if let Some(family) = shared::sanitize_text_label_font_family(rec.get("fontFamily")) {
            entry.insert("fontFamily".into(), json!(family));
        }
        if let Some(a) = rec.get("angle").and_then(Value::as_f64) {
            let angle = ((a % 360.0) + 360.0) % 360.0;
            if angle != 0.0 {
                entry.insert("angle".into(), num(angle));
            }
        }
        if let Some(c) = rec.get("color").and_then(Value::as_str)
            && c.len() == 7
            && c.starts_with('#')
            && c[1..].bytes().all(|b| b.is_ascii_hexdigit())
        {
            entry.insert("color".into(), json!(c));
        }
        clean.push(Value::Object(entry));
    }
    layout.insert("texts".into(), Value::Array(clean));
}

/// `sanitizeLayoutImages`: cap the placed pictures — count, a positive bounded size, and a `src`
/// that is a safe relative path, since it becomes a URL the client fetches.
pub fn sanitize_layout_images(layout: &mut Map<String, Value>) {
    let Some(Value::Array(images)) = layout.get("images") else {
        return;
    };
    let max_px = shared::MAX_IMAGE_FOOTPRINT_TILES * shared::TILE_SIZE;
    let mut clean: Vec<Value> = Vec::new();
    for img in images {
        if clean.len() >= shared::MAX_PLACED_IMAGES {
            break;
        }
        let Some(rec) = img.as_object() else { continue };
        if !rec.get("uid").is_some_and(Value::is_string) || !is_number(rec.get("x")) || !is_number(rec.get("y")) {
            continue;
        }
        let Some(image_id) = rec.get("imageId").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
            continue;
        };
        let w = js::number(rec.get("width"));
        let h = js::number(rec.get("height"));
        if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 || w > max_px || h > max_px {
            continue;
        }
        let mut entry = Map::new();
        entry.insert("uid".into(), rec["uid"].clone());
        entry.insert("x".into(), rec["x"].clone());
        entry.insert("y".into(), rec["y"].clone());
        entry.insert("width".into(), num(w));
        entry.insert("height".into(), num(h));
        entry.insert("imageId".into(), json!(image_id));
        if let Some(src) = rec.get("src").and_then(Value::as_str).filter(|s| is_safe_asset_path(s)) {
            entry.insert("src".into(), json!(src));
        }
        if rec.get("flippedHorizontally") == Some(&Value::Bool(true)) {
            entry.insert("flippedHorizontally".into(), json!(true));
        }
        if rec.get("flippedVertically") == Some(&Value::Bool(true)) {
            entry.insert("flippedVertically".into(), json!(true));
        }
        // Normalized, not just type-checked: a NaN or 1e9 angle would draw the picture somewhere
        // nobody placed it.
        let ang = js::number(rec.get("angle"));
        if ang.is_finite() && ang % 360.0 != 0.0 {
            entry.insert("angle".into(), num(((ang % 360.0) + 360.0) % 360.0));
        }
        let op = js::number(rec.get("opacity"));
        if op.is_finite() && (0.0..1.0).contains(&op) {
            entry.insert("opacity".into(), num(op));
        }
        clean.push(Value::Object(entry));
    }
    layout.insert("images".into(), Value::Array(clean));
}

/// `isSafeAssetPath`: relative, no traversal, no scheme or protocol-relative host, an image
/// extension, and bounded.
pub fn is_safe_asset_path(p: &str) -> bool {
    // `p.length` counts UTF-16 units.
    let len = p.encode_utf16().count();
    if len == 0 || len > 200 {
        return false;
    }
    if p.starts_with('/') || p.starts_with('\\') {
        return false;
    }
    if p.contains("..") || p.contains('\\') || p.contains("://") || p.contains('\0') {
        return false;
    }
    let lower = p.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".gif", ".webp"]
        .iter()
        .any(|e| lower.ends_with(e))
}

/// `sanitizeAction`: one action from an untrusted payload — https-only iframes, closed sets
/// elsewhere, numbers clamped. `None` for anything malformed (dropped, not defaulted).
///
/// Note the appliance case is ported as it stands: only `pose: 'coffee'` survives, so a placed
/// `drink`/`pet_feed` override is dropped on the write path today.
pub fn sanitize_action(raw: &Value) -> Option<Value> {
    let rec = raw.as_object()?;
    let kind = rec.get("kind").and_then(Value::as_str)?;
    Some(match kind {
        "meetingRoom" => {
            let name = shared::clean_name(rec.get("meetingRoomName"), shared::MAX_NAME_LEN);
            let mut o = json!({ "kind": "meetingRoom", "video": rec.get("video") != Some(&Value::Bool(false)) });
            if !name.is_empty() {
                o["meetingRoomName"] = json!(name);
            }
            o
        }
        "iframe" => {
            let url: String = match rec.get("url") {
                Some(Value::String(s)) => {
                    let t = s.trim_matches(js::is_space);
                    // `slice(0, 500)` counts UTF-16 units.
                    let mut out = String::new();
                    let mut n = 0;
                    for c in t.chars() {
                        n += c.len_utf16();
                        if n > MAX_IFRAME_URL_LEN {
                            break;
                        }
                        out.push(c);
                    }
                    out
                }
                _ => String::new(),
            };
            if !url.starts_with("https://") {
                return None;
            }
            json!({ "kind": "iframe", "url": url })
        }
        "appliance" => {
            if rec.get("pose").and_then(Value::as_str) != Some("coffee") {
                return None;
            }
            json!({ "kind": "appliance", "pose": "coffee" })
        }
        "meetingManager" | "arcade" | "timeClock" | "portal" | "toggle" | "spawnPoint" | "petScores"
        | "talkingObject" | "raceFinish" | "raceRecords" => json!({ "kind": kind }),
        "raceGate" => json!({ "kind": "raceGate", "gate": num(race_index(rec.get("gate"))) }),
        "raceStart" => {
            let dir = match rec.get("dir") {
                None => -1.0,
                d if js::number(d) < 0.0 => -1.0,
                d => js::number_or_zero(d).floor() % 360.0,
            };
            json!({ "kind": "raceStart", "slot": num(race_index(rec.get("slot"))), "dir": num(dir) })
        }
        "tvScreen" => match shared::parse_tv_screen_rect(rec.get("screen")) {
            Some(s) => {
                json!({ "kind": "tvScreen", "screen": { "x": num(s.x), "y": num(s.y), "w": num(s.w), "h": num(s.h) } })
            }
            None => json!({ "kind": "tvScreen" }),
        },
        _ => return None,
    })
}

/// `sanitizeLayoutActions`: tile actions (resized to `cols × rows`), surfaces (known kinds,
/// cells of this map, deduplicated and sorted) and per-placement action/approach overrides.
pub fn sanitize_layout_actions(layout: &mut Map<String, Value>) {
    let dim = |k: &str| layout.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    let total_f = dim("cols") * dim("rows");
    let total = if total_f.is_finite() && total_f > 0.0 {
        total_f as usize
    } else {
        0
    };
    if let Some(Value::Array(actions)) = layout.get("tileActions") {
        let mut clean = vec![Value::Null; total];
        for (i, slot) in clean.iter_mut().enumerate().take(actions.len()) {
            *slot = sanitize_action(&actions[i]).unwrap_or(Value::Null);
        }
        layout.insert("tileActions".into(), Value::Array(clean));
    }
    match layout.get("surfaces") {
        Some(Value::Object(surfaces)) => {
            let mut clean = Map::new();
            for (kind, cells) in surfaces {
                let Value::Array(cells) = cells else { continue };
                if !shared::is_surface_kind(kind) {
                    continue;
                }
                let mut seen: Vec<u64> = cells
                    .iter()
                    .map(|raw| js::number(Some(raw)).floor())
                    .filter(|c| c.is_finite() && *c >= 0.0 && (*c as usize) < total)
                    .map(|c| c as u64)
                    .collect();
                seen.sort_unstable();
                seen.dedup();
                if !seen.is_empty() {
                    clean.insert(kind.clone(), json!(seen));
                }
            }
            if clean.is_empty() {
                layout.remove("surfaces");
            } else {
                layout.insert("surfaces".into(), Value::Object(clean));
            }
        }
        Some(_) => {
            layout.remove("surfaces");
        }
        None => {}
    }
    if let Some(Value::Array(furniture)) = layout.get_mut("furniture") {
        for item in furniture.iter_mut() {
            let Some(rec) = item.as_object_mut() else { continue };
            if let Some(action) = rec.get("action") {
                match sanitize_action(action) {
                    Some(a) => {
                        rec.insert("action".into(), a);
                    }
                    None => {
                        rec.remove("action");
                    }
                }
            }
            if let Some(sides) = rec.get("approachSides") {
                let mut clean: Vec<&str> = Vec::new();
                for s in sides.as_array().into_iter().flatten().filter_map(Value::as_str) {
                    if matches!(s, "N" | "S" | "E" | "W") && !clean.contains(&s) {
                        clean.push(s);
                    }
                }
                if clean.is_empty() {
                    rec.remove("approachSides");
                } else {
                    let v = json!(clean);
                    rec.insert("approachSides".into(), v);
                }
            }
            if let Some(t) = rec.get("approachThrough") {
                if *t == Value::Bool(true) {
                    rec.insert("approachThrough".into(), json!(true));
                } else {
                    rec.remove("approachThrough");
                }
            }
        }
    }
}

/// The three in the order every write path applies them: texts, then actions, then images.
pub fn sanitize_layout_value(layout: &mut Map<String, Value>) {
    sanitize_layout_texts(layout);
    sanitize_layout_actions(layout);
    sanitize_layout_images(layout);
}

/// [`sanitize_layout_value`] for a typed layout.
pub fn sanitize_layout(layout: &Layout) -> Layout {
    let mut v = serde_json::to_value(layout).expect("a Layout always serializes");
    if let Value::Object(map) = &mut v {
        sanitize_layout_value(map);
    }
    serde_json::from_value(v).expect("sanitizing only removes or clamps typed fields")
}
