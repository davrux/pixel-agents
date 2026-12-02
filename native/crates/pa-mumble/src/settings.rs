//! Local Mumble configuration (`settings.ts`, `accelerator.ts`).
//!
//! Nothing here reaches the pixel-agents server: the connection details live in `mumble.json`, the
//! two secrets (server password, certificate passphrase) go through the platform's secret store
//! (the owner of that is pa-platform; here they are plain runtime fields that are never
//! serialised), and the client certificate stays where the user put it: only its path is kept.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;

/// The file's name inside the data directory.
pub const SETTINGS_FILE: &str = "mumble.json";
/// A PKCS#12 identity is a few kB; anything larger is not one.
pub const MAX_CERT_BYTES: usize = 64 * 1024;
/// The default Mumble port.
pub const DEFAULT_PORT: u16 = 64738;

/// The server password and the certificate passphrase. Write-only in the settings view and kept
/// by the platform's secret store, never in `mumble.json`.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secrets {
    /// Server password (`""` = none).
    pub password: String,
    /// PKCS#12 passphrase (`""` = none).
    pub passphrase: String,
}

impl std::fmt::Debug for Secrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Secrets")
            .field(
                "password",
                &if self.password.is_empty() {
                    ""
                } else {
                    "<set>"
                },
            )
            .field(
                "passphrase",
                &if self.passphrase.is_empty() {
                    ""
                } else {
                    "<set>"
                },
            )
            .finish()
    }
}

/// `mumble.json`. The serialised key order is the original's, and so are the sanitising rules.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// Server host (an address as typed; trimmed on save, at most 255 characters).
    pub host: String,
    /// Port, 1..=65535.
    pub port: u16,
    /// User name, at most 64 UTF-16 units; empty connects as `player`.
    pub username: String,
    /// Channel to join once the tree has synced, at most 128 units; empty stays where we land.
    pub channel: String,
    /// PKCS#12 identity path.
    pub cert_path: Option<String>,
    /// Connect on start (while the enable toggle has never been touched).
    pub auto_connect: bool,
    /// Accelerator that toggles the mic (Electron syntax, canonical order).
    pub hotkey_mute_mic: String,
    /// Accelerator that toggles deafen.
    pub hotkey_deafen: String,
    /// Runtime only: never written to `mumble.json`.
    #[serde(skip)]
    pub secrets: Secrets,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: DEFAULT_PORT,
            username: String::new(),
            channel: String::new(),
            cert_path: None,
            auto_connect: false,
            hotkey_mute_mic: String::new(),
            hotkey_deafen: String::new(),
            secrets: Secrets::default(),
        }
    }
}

impl Settings {
    /// `loadMumbleSettings` over the file's text: an unparsable file, or one that is not an
    /// object, gives the defaults, and every field is coerced on its own.
    pub fn parse(text: &str) -> Settings {
        let Ok(v) = serde_json::from_str::<Value>(text) else {
            return Settings::default();
        };
        let Some(o) = v.as_object() else {
            return Settings::default();
        };
        let get = |k: &str| o.get(k);
        Settings {
            host: str_or(get("host"), ""),
            port: port(get("port")),
            username: slice_utf16(&str_or(get("username"), ""), 64),
            channel: slice_utf16(&str_or(get("channel"), ""), 128),
            cert_path: cert_path(get("certPath")),
            auto_connect: get("autoConnect") == Some(&Value::Bool(true)),
            hotkey_mute_mic: sanitize_hotkey(get("hotkeyMuteMic")),
            hotkey_deafen: sanitize_hotkey(get("hotkeyDeafen")),
            secrets: Secrets::default(),
        }
    }

    /// Loads the file; a missing or unreadable one is the defaults.
    pub fn load(path: &Path) -> Settings {
        std::fs::read_to_string(path)
            .map(|t| Settings::parse(&t))
            .unwrap_or_default()
    }

    /// `saveMumbleSettings`' merge: `patch` over `self`. A field the patch leaves out keeps its
    /// value; a non-string for a string field keeps the current value; the host, user name and
    /// channel are trimmed and cut; the hotkeys are sanitised; and one key cannot mean two
    /// things, so if both hotkeys are equal the deafen one is cleared (the mic keeps it).
    pub fn patched(&self, patch: &Value) -> Settings {
        let p = patch.as_object();
        let get = |k: &str| p.and_then(|o| o.get(k));
        let mut next = self.clone();
        if let Some(v) = get("host") {
            next.host = slice_utf16(js_trim(&str_or(Some(v), &self.host)), 255);
        }
        if let Some(v) = get("port") {
            next.port = port(Some(v));
        }
        if let Some(v) = get("username") {
            next.username = slice_utf16(js_trim(&str_or(Some(v), &self.username)), 64);
        }
        if let Some(v) = get("channel") {
            next.channel = slice_utf16(js_trim(&str_or(Some(v), &self.channel)), 128);
        }
        if let Some(v) = get("certPath") {
            next.cert_path = cert_path(Some(v));
        }
        if let Some(v) = get("autoConnect") {
            next.auto_connect = *v == Value::Bool(true);
        }
        if let Some(v) = get("hotkeyMuteMic") {
            next.hotkey_mute_mic = sanitize_hotkey(Some(v));
        }
        if let Some(v) = get("hotkeyDeafen") {
            next.hotkey_deafen = sanitize_hotkey(Some(v));
        }
        if !next.hotkey_deafen.is_empty() && next.hotkey_deafen == next.hotkey_mute_mic {
            next.hotkey_deafen.clear();
        }
        next
    }

    /// `JSON.stringify(settings)`: compact, in the original's key order.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_owned())
    }

    /// Writes the file. The original overwrites in place; this writes a temporary file beside it
    /// and renames, so a crash cannot leave half a file.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension(format!("json.tmp{}", std::process::id()));
        std::fs::write(&tmp, self.to_json())?;
        std::fs::rename(&tmp, path).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
    }

    /// The name connected with: `player` when none is set (the form's placeholder says
    /// "(your display name)", but the world's display name was never used).
    pub fn connect_name(&self) -> &str {
        if self.username.is_empty() {
            "player"
        } else {
            &self.username
        }
    }
}

/// `readCertFile`: the identity bytes, or `None` when the path is unset, the file is missing,
/// empty or larger than [`MAX_CERT_BYTES`] (the caller then connects as a guest).
pub fn read_cert_file(path: Option<&str>) -> Option<Vec<u8>> {
    let path = path.filter(|p| !p.is_empty())?;
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() == 0 || meta.len() > MAX_CERT_BYTES as u64 {
        return None;
    }
    let data = std::fs::read(path).ok()?;
    (!data.is_empty() && data.len() <= MAX_CERT_BYTES).then_some(data)
}

fn str_or(v: Option<&Value>, fallback: &str) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        _ => fallback.to_owned(),
    }
}

fn cert_path(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

/// `port()`: `Number(value)` must be an integer in 1..=65535, else the default.
fn port(v: Option<&Value>) -> u16 {
    let n = v.map_or(f64::NAN, js_number);
    if n.is_finite() && n.fract() == 0.0 && n > 0.0 && n < 65536.0 {
        n as u16
    } else {
        DEFAULT_PORT
    }
}

/// JavaScript's `Number(value)` for a JSON value.
pub fn js_number(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => js_string_to_number(s),
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Null => 0.0,
        Value::Array(a) => match a.as_slice() {
            [] => 0.0,
            [one] => match one {
                // `String([x])` is `String(x)`; nested arrays flatten the same way.
                Value::Null => 0.0,
                other => js_number(&Value::String(js_to_string(other))),
            },
            _ => f64::NAN,
        },
        Value::Object(_) => f64::NAN,
    }
}

fn js_to_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null => String::new(),
        Value::Array(a) => a.iter().map(js_to_string).collect::<Vec<_>>().join(","),
        Value::Object(_) => "[object Object]".to_owned(),
    }
}

/// `StringToNumber`: trimmed, empty is 0, decimal with exponent, `Infinity`, and the `0x`/`0o`/`0b`
/// radix forms (which take no sign); anything else is NaN.
fn js_string_to_number(s: &str) -> f64 {
    let t = js_trim(s);
    if t.is_empty() {
        return 0.0;
    }
    for (prefix, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0o", 8),
        ("0O", 8),
        ("0b", 2),
        ("0B", 2),
    ] {
        if let Some(rest) = t.strip_prefix(prefix) {
            return if rest.is_empty() || !rest.chars().all(|c| c.is_digit(radix)) {
                f64::NAN
            } else {
                rest.chars().fold(0f64, |acc, c| {
                    acc * f64::from(radix) + f64::from(c.to_digit(radix).unwrap_or(0))
                })
            };
        }
    }
    let (sign, body) = match t.as_bytes()[0] {
        b'-' => (-1.0, &t[1..]),
        b'+' => (1.0, &t[1..]),
        _ => (1.0, t),
    };
    if body == "Infinity" {
        return sign * f64::INFINITY;
    }
    // StrDecimalLiteral: digits [. digits] [e[+-]digits] | . digits [exp]
    let b = body.as_bytes();
    let mut i = 0;
    let digits = |i: &mut usize| {
        let s = *i;
        while *i < b.len() && b[*i].is_ascii_digit() {
            *i += 1;
        }
        *i - s
    };
    let int = digits(&mut i);
    let mut frac = 0;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        frac = digits(&mut i);
    }
    if int == 0 && frac == 0 {
        return f64::NAN;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        if digits(&mut i) == 0 {
            return f64::NAN;
        }
    }
    if i != b.len() {
        return f64::NAN;
    }
    body.parse::<f64>().map_or(f64::NAN, |v| sign * v)
}

/// ECMAScript `WhiteSpace` and `LineTerminator`: what `String.prototype.trim` strips.
pub fn is_js_whitespace(c: char) -> bool {
    matches!(
        c,
        '\u{9}' | '\u{a}' | '\u{b}' | '\u{c}' | '\u{d}' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// `String.prototype.trim`.
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_whitespace)
}

/// `s.slice(0, n)` counted in UTF-16 units. A cut through a surrogate pair leaves a lone surrogate
/// in JavaScript, which a Rust string cannot hold: the half pair is dropped.
pub fn slice_utf16(s: &str, n: usize) -> String {
    let mut units = 0;
    let mut out = String::new();
    for c in s.chars() {
        let w = c.len_utf16();
        if units + w > n {
            break;
        }
        units += w;
        out.push(c);
    }
    out
}

// ---- hotkeys ----------------------------------------------------------------------------------------

/// Modifier canonical order, so `Shift+Ctrl+M` and `Ctrl+Shift+M` are one string.
const MOD_ORDER: [&str; 4] = ["Ctrl", "Alt", "Shift", "Super"];
/// Longest legal value: four modifiers, a `+` each, and an 8-character key name.
const MAX_HOTKEY_LEN: usize = 40;

fn is_hotkey_key(k: &str) -> bool {
    if k.len() == 1 && k.as_bytes()[0].is_ascii_uppercase()
        || k.len() == 1 && k.as_bytes()[0].is_ascii_digit()
    {
        return true;
    }
    if let Some(n) = k.strip_prefix('F')
        && !n.is_empty()
        && n.bytes().all(|b| b.is_ascii_digit())
        && !n.starts_with('0')
        && n.parse::<u32>().is_ok_and(|n| (1..=24).contains(&n))
    {
        return true;
    }
    matches!(
        k,
        "Space"
            | "Up"
            | "Down"
            | "Left"
            | "Right"
            | "Home"
            | "End"
            | "PageUp"
            | "PageDown"
            | "Insert"
            | "Delete"
    )
}

/// `sanitizeHotkey`: a stored or incoming accelerator normalised to canonical modifier order, or
/// `""` when it is not a string, not in the grammar, or would fire on plain typing. The grammar is
/// deliberately a subset of Electron's: modifiers from a fixed set, one key from a fixed set, and,
/// unless the key is an F-key, at least one modifier stronger than Shift.
pub fn sanitize_hotkey(value: Option<&Value>) -> String {
    let Some(Value::String(s)) = value else {
        return String::new();
    };
    sanitize_hotkey_str(s)
}

/// [`sanitize_hotkey`] for a string.
pub fn sanitize_hotkey_str(s: &str) -> String {
    let raw = js_trim(s);
    if raw.is_empty() || raw.encode_utf16().count() > MAX_HOTKEY_LEN {
        return String::new();
    }
    let parts: Vec<&str> = raw.split('+').collect();
    let key = parts[parts.len() - 1];
    if !is_hotkey_key(key) {
        return String::new();
    }
    let mut mods: Vec<&str> = Vec::new();
    for m in &parts[..parts.len() - 1] {
        if !MOD_ORDER.contains(m) || mods.contains(m) {
            return String::new();
        }
        mods.push(m);
    }
    let is_f_key =
        key.starts_with('F') && key[1..].bytes().all(|b| b.is_ascii_digit()) && key.len() > 1;
    let has_real_modifier = mods.iter().any(|m| *m != "Shift");
    if !has_real_modifier && !is_f_key {
        return String::new();
    }
    let mut out: Vec<&str> = MOD_ORDER
        .iter()
        .copied()
        .filter(|m| mods.contains(m))
        .collect();
    out.push(key);
    out.join("+")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mumble_57_defaults_serialise_in_the_originals_key_order() {
        assert_eq!(
            Settings::default().to_json(),
            r#"{"host":"","port":64738,"username":"","channel":"","certPath":null,"autoConnect":false,"hotkeyMuteMic":"","hotkeyDeafen":""}"#
        );
    }

    #[test]
    fn load_coerces_every_field_on_its_own() {
        let s = Settings::parse(
            r#"{"host":5,"port":"8080","username":"x","channel":null,"certPath":"","autoConnect":1,"hotkeyMuteMic":"shift+ctrl+m"}"#,
        );
        assert_eq!(s.host, "");
        assert_eq!(s.port, 8080);
        assert_eq!(s.username, "x");
        assert!(s.cert_path.is_none());
        assert!(!s.auto_connect);
        assert_eq!(s.hotkey_mute_mic, "");
        for junk in ["", "{", "null", "5", "[]", "\"x\""] {
            assert_eq!(Settings::parse(junk), Settings::default(), "{junk:?}");
        }
    }

    #[test]
    fn save_trims_cuts_and_keeps_the_mic_hotkey() {
        let cur = Settings {
            host: "old".into(),
            ..Default::default()
        };
        let n = cur.patched(&json!({"host": "  h.example  ", "port": "0x50", "hotkeyMuteMic": "Shift+Ctrl+M", "hotkeyDeafen": "Ctrl+Shift+M"}));
        assert_eq!(n.host, "h.example");
        assert_eq!(n.port, 80);
        assert_eq!(n.hotkey_mute_mic, "Ctrl+Shift+M");
        assert_eq!(n.hotkey_deafen, "", "equal hotkeys: the mic keeps it");
        let n = cur.patched(&json!({"host": 7, "port": 70000, "username": "a".repeat(100)}));
        assert_eq!(n.host, "old", "a non-string keeps the current value");
        assert_eq!(n.port, DEFAULT_PORT);
        assert_eq!(n.username.len(), 64);
    }

    #[test]
    fn js_number_conversions() {
        for (v, want) in [
            (json!("  42 "), 42.0),
            (json!("080"), 80.0),
            (json!("1e2"), 100.0),
            (json!(".5"), 0.5),
            (json!(true), 1.0),
            (json!(null), 0.0),
            (json!([7]), 7.0),
            (json!("0b101"), 5.0),
            (json!("-0x10"), f64::NAN),
            (json!("1_0"), f64::NAN),
            (json!("inf"), f64::NAN),
            (json!({}), f64::NAN),
            (json!([1, 2]), f64::NAN),
        ] {
            let got = js_number(&v);
            assert!(
                got == want || (got.is_nan() && want.is_nan()),
                "{v}: {got} vs {want}"
            );
        }
    }

    #[test]
    fn utf16_slicing_never_holds_half_a_pair() {
        assert_eq!(slice_utf16("ab😀c", 3), "ab");
        assert_eq!(slice_utf16("ab😀c", 4), "ab😀");
        assert_eq!(
            js_trim("\u{feff} x\u{a0}\u{85}"),
            "x\u{a0}\u{85}",
            "NEL is not JavaScript whitespace"
        );
        assert_eq!(js_trim("\u{feff} x\u{a0}"), "x");
    }
}
