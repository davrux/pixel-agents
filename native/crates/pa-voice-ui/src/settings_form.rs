//! The settings view's draft and its Save validation (MUMBLE-48, MUMBLE-49, MUMBLE-57,
//! mumble.md 6.28): port 1..65535 (blank = 64738), two equal non-empty hotkeys refused, blank
//! secret fields leave stored secrets alone, clearing the identity clears the passphrase.

use pa_mumble::Settings;
use pa_mumble::settings::DEFAULT_PORT;
use serde_json::{Value, json};

use crate::hotkey::HotkeyRecorder;

/// A refusal of Save, shown as a message box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsError {
    /// The port is not an integer in 1..65535.
    Port,
    /// The two hotkeys are equal.
    SameHotkeys,
}

impl SettingsError {
    /// The message text of the original.
    pub fn message(&self) -> &'static str {
        match self {
            SettingsError::Port => "Port must be a number between 1 and 65535.",
            SettingsError::SameHotkeys => {
                "The two hotkeys must differ — one key cannot both mute the mic and silence everyone."
            }
        }
    }
}

/// The form's fields. Secrets are write-only: they start empty on every open.
#[derive(Debug, Clone, Default)]
pub struct SettingsDraft {
    /// Server (max 255).
    pub host: String,
    /// Port text (max 5).
    pub port: String,
    /// Name (max 64).
    pub username: String,
    /// Channel (max 128).
    pub channel: String,
    /// Server password, typed (max 128); empty = leave unchanged.
    pub password: String,
    /// Identity passphrase, typed (max 128); empty = leave unchanged.
    pub passphrase: String,
    /// PKCS#12 identity path.
    pub cert_path: Option<String>,
    /// Connect on start.
    pub auto_connect: bool,
    /// Hotkey: mute mic.
    pub hotkey_mic: String,
    /// Hotkey: deafen.
    pub hotkey_deafen: String,
    /// Recorder of the first hotkey.
    pub rec_mic: HotkeyRecorder,
    /// Recorder of the second hotkey.
    pub rec_deafen: HotkeyRecorder,
}

impl SettingsDraft {
    /// The form for the stored settings (secrets empty).
    pub fn from_settings(s: &Settings) -> Self {
        Self {
            host: s.host.clone(),
            port: s.port.to_string(),
            username: s.username.clone(),
            channel: s.channel.clone(),
            password: String::new(),
            passphrase: String::new(),
            cert_path: s.cert_path.clone(),
            auto_connect: s.auto_connect,
            hotkey_mic: s.hotkey_mute_mic.clone(),
            hotkey_deafen: s.hotkey_deafen.clone(),
            rec_mic: HotkeyRecorder::default(),
            rec_deafen: HotkeyRecorder::default(),
        }
    }

    /// *Clear* on the identity row: the path and the passphrase field.
    pub fn clear_identity(&mut self) {
        self.cert_path = None;
        self.passphrase.clear();
    }

    /// The suggested server (MUMBLE-49): fills what the suggestion names.
    pub fn apply_suggestion(&mut self, host: &str, port: u16, channel: Option<&str>) {
        self.host = host.to_owned();
        self.port = port.to_string();
        if let Some(c) = channel.filter(|c| !c.is_empty()) {
            self.channel = c.to_owned();
        }
    }

    /// Validates and builds the patch for `MumbleHandle::save_settings`.
    pub fn to_patch(&self) -> Result<Value, SettingsError> {
        let port = parse_port(&self.port)?;
        if !self.hotkey_mic.is_empty() && self.hotkey_mic == self.hotkey_deafen {
            return Err(SettingsError::SameHotkeys);
        }
        let mut o = serde_json::Map::new();
        o.insert("host".into(), json!(self.host.trim()));
        o.insert("port".into(), json!(port));
        o.insert("username".into(), json!(self.username.trim()));
        o.insert("channel".into(), json!(self.channel.trim()));
        o.insert("certPath".into(), json!(self.cert_path));
        o.insert("autoConnect".into(), json!(self.auto_connect));
        o.insert("hotkeyMuteMic".into(), json!(self.hotkey_mic));
        o.insert("hotkeyDeafen".into(), json!(self.hotkey_deafen));
        if !self.password.is_empty() {
            o.insert("password".into(), json!(self.password));
        }
        // Clearing the identity also clears a stored passphrase (an empty string clears it).
        if self.cert_path.is_none() {
            o.insert("passphrase".into(), json!(""));
        } else if !self.passphrase.is_empty() {
            o.insert("passphrase".into(), json!(self.passphrase));
        }
        Ok(Value::Object(o))
    }

    /// Whether a secret was typed (for the no-keychain notice).
    pub fn typed_secret(&self) -> bool {
        !self.password.is_empty() || !self.passphrase.is_empty()
    }
}

/// A blank port is 64738; otherwise digits only, 1..65535.
fn parse_port(s: &str) -> Result<u16, SettingsError> {
    let t = s.trim();
    if t.is_empty() {
        return Ok(DEFAULT_PORT);
    }
    if !t.bytes().all(|b| b.is_ascii_digit()) {
        return Err(SettingsError::Port);
    }
    match t.parse::<u32>() {
        Ok(n @ 1..=65535) => Ok(n as u16),
        _ => Err(SettingsError::Port),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft() -> SettingsDraft {
        SettingsDraft::from_settings(&Settings::default())
    }

    #[test]
    fn mumble_48_port_rules() {
        let mut d = draft();
        d.port = "".into();
        assert_eq!(d.to_patch().unwrap()["port"], 64738);
        for bad in ["0", "65536", "12x", "-1", "1.5", "99999999999"] {
            d.port = bad.into();
            assert_eq!(d.to_patch(), Err(SettingsError::Port), "{bad}");
        }
        d.port = " 443 ".into();
        assert_eq!(d.to_patch().unwrap()["port"], 443);
    }

    #[test]
    fn mumble_58_equal_hotkeys_refused() {
        let mut d = draft();
        d.hotkey_mic = "Ctrl+M".into();
        d.hotkey_deafen = "Ctrl+M".into();
        assert_eq!(d.to_patch(), Err(SettingsError::SameHotkeys));
        d.hotkey_deafen = "".into();
        assert!(d.to_patch().is_ok());
        d.hotkey_mic.clear();
        assert!(d.to_patch().is_ok(), "two empty hotkeys are fine");
    }

    #[test]
    fn mumble_48_secrets_are_write_only_and_identity_clear_clears_passphrase() {
        let mut d = draft();
        d.cert_path = Some("/a.p12".into());
        let p = d.to_patch().unwrap();
        assert!(p.get("password").is_none() && p.get("passphrase").is_none());
        d.password = "pw".into();
        d.passphrase = "pp".into();
        let p = d.to_patch().unwrap();
        assert_eq!(p["password"], "pw");
        assert_eq!(p["passphrase"], "pp");
        d.clear_identity();
        let p = d.to_patch().unwrap();
        assert_eq!(p["passphrase"], "");
        assert_eq!(p["certPath"], Value::Null);
    }

    #[test]
    fn mumble_49_suggestion_fills_the_form() {
        let mut d = draft();
        d.apply_suggestion("m.example", 64739, Some("Lobby"));
        assert_eq!(
            (d.host.as_str(), d.port.as_str(), d.channel.as_str()),
            ("m.example", "64739", "Lobby")
        );
        d.apply_suggestion("n.example", 64738, None);
        assert_eq!(
            d.channel, "Lobby",
            "no suggested channel keeps what is typed"
        );
    }
}
