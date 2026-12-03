//! The viewer's own settings (`settingsLoaded`, UI-40/UI-88), stored per account on the server.
//!
//! One copy for the whole client: the camera honours `camera_follow`, the labels read
//! `always_show_labels`, the chimes and the race speaker read `sound_on` and `volume`, and the
//! settings panel writes them (and sends the change to the server). [`crate::CorePlugin`] applies
//! every `settingsLoaded` in `PreUpdate`, after the connection delivered it, so a panel reading
//! the resource in `Update` already sees the new values.

use bevy::prelude::*;
use serde_json::Value;

/// `WARP_STYLES` (`shared/src/office/effects.ts`): id and label, in the order Settings offers them.
pub const WARP_STYLES: [(&str, &str); 6] = [
    ("matrix", "Matrix"),
    ("beam", "Beam"),
    ("phoenix", "Phoenix"),
    ("implode", "Implosion"),
    ("smoke", "Smoke"),
    ("fold", "Fold"),
];
pub const DEFAULT_WARP_STYLE: &str = "matrix";

pub fn is_warp_style(id: &str) -> bool {
    WARP_STYLES.iter().any(|(s, _)| *s == id)
}

/// The viewer's own settings, stored per account on the server.
#[derive(Resource, Clone, Debug, PartialEq)]
pub struct ViewerSettings {
    pub sound_on: bool,
    /// 0..=1.
    pub volume: f32,
    pub always_show_labels: bool,
    pub camera_follow: bool,
    pub iframe_overlay: bool,
    pub warp_style: String,
    /// `""` = "your own colours", else a `helmets()` id.
    pub helmet: String,
    /// A `KART_SPECS` id.
    pub kart_spec: String,
}

/// The defaults before `settingsLoaded` (UI-88).
impl Default for ViewerSettings {
    fn default() -> Self {
        ViewerSettings {
            sound_on: true,
            volume: 1.0,
            always_show_labels: false,
            camera_follow: true,
            iframe_overlay: false,
            warp_style: DEFAULT_WARP_STYLE.into(),
            helmet: String::new(),
            kart_spec: pa_race::kart_spec::DEFAULT_KART_SPEC.id.into(),
        }
    }
}

impl ViewerSettings {
    /// Apply a `settingsLoaded` body with the TypeScript's exact rules: absent sound = on, a
    /// non-number volume = 1, unknown warp / helmet ids ignored, an empty kart spec ignored.
    pub fn apply(&mut self, b: &Value) {
        self.sound_on = b.get("soundEnabled") != Some(&Value::Bool(false));
        self.volume = b
            .get("alertVolume")
            .and_then(Value::as_f64)
            .map_or(1.0, |v| v.clamp(0.0, 1.0) as f32);
        self.always_show_labels = truthy(b.get("alwaysShowLabels"));
        self.camera_follow = b.get("cameraFollow") != Some(&Value::Bool(false));
        self.iframe_overlay = b.get("iframeOverlay") == Some(&Value::Bool(true));
        if let Some(w) = b.get("warpStyle").and_then(Value::as_str)
            && is_warp_style(w)
        {
            self.warp_style = w.into();
        }
        if let Some(h) = b.get("helmet").and_then(Value::as_str)
            && pa_race::helmets::is_helmet_id(h)
        {
            self.helmet = h.into();
        }
        if let Some(k) = b.get("kartSpec").and_then(Value::as_str)
            && !k.is_empty()
        {
            self.kart_spec = k.into();
        }
    }
}

/// JavaScript's `!!v` for a JSON value.
pub fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn settings_loaded_rules() {
        let mut s = ViewerSettings::default();
        s.apply(&json!({}));
        assert!(s.sound_on && s.camera_follow && !s.iframe_overlay && !s.always_show_labels);
        assert_eq!(s.volume, 1.0);
        s.apply(&json!({
            "soundEnabled": false, "alertVolume": 0.25, "alwaysShowLabels": 1, "cameraFollow": false,
            "iframeOverlay": "yes", "warpStyle": "phoenix", "helmet": "cherry-spots", "kartSpec": "gripper"
        }));
        assert!(!s.sound_on && !s.camera_follow && s.always_show_labels);
        assert!(!s.iframe_overlay, "only `true` turns the overlay on");
        assert_eq!(
            (s.volume, s.warp_style.as_str(), s.helmet.as_str(), s.kart_spec.as_str()),
            (0.25, "phoenix", "cherry-spots", "gripper")
        );
        s.apply(&json!({ "warpStyle": "nope", "helmet": "nope", "kartSpec": "" }));
        assert_eq!(
            (s.warp_style.as_str(), s.helmet.as_str(), s.kart_spec.as_str()),
            ("phoenix", "cherry-spots", "gripper")
        );
        s.apply(&json!({ "helmet": "" }));
        assert_eq!(s.helmet, "", "the empty helmet is a real choice");
    }
}
