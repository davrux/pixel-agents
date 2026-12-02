//! The accelerator grammar of the two Mumble hotkeys. TS: `desktop/src/mumble/accelerator.ts`
//! (`sanitizeHotkey`), MUMBLE-47.
//!
//! The grammar is deliberately a subset of what any OS accepts: modifiers from a fixed set, one key
//! from a fixed set, and (unless the key is an F-key) at least one modifier stronger than Shift, so
//! a hotkey can never swallow plain typing once it is grabbed system-wide. Canonical order of
//! modifiers is `Ctrl+Alt+Shift+Super`, so `Shift+Ctrl+M` and `Ctrl+Shift+M` are one string.

/// Modifier canonical order.
const MOD_ORDER: [&str; 4] = ["Ctrl", "Alt", "Shift", "Super"];
/// Longest legal value, in UTF-16 units (JS `string.length`).
const MAX_LENGTH: usize = 40;

/// A parsed accelerator.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Accelerator {
    /// Modifiers in canonical order.
    pub modifiers: Vec<String>,
    /// Key name (`A`-`Z`, `0`-`9`, `F1`-`F24`, `Space`, `Up`, `Down`, `Left`, `Right`, `Home`,
    /// `End`, `PageUp`, `PageDown`, `Insert`, `Delete`).
    pub key: String,
}

/// JavaScript's `String.prototype.trim` whitespace set (WhiteSpace + LineTerminator).
fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\u{b}'
            | '\u{c}'
            | ' '
            | '\u{a0}'
            | '\u{feff}'
            | '\n'
            | '\r'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
    )
}

/// `KEY_RE` of the TypeScript: one of the fixed key names.
fn valid_key(key: &str) -> bool {
    const NAMED: [&str; 10] = [
        "Space", "Up", "Down", "Left", "Right", "Home", "End", "PageUp", "PageDown", "Insert",
    ];
    if key == "Delete" || NAMED.contains(&key) {
        return true;
    }
    let b = key.as_bytes();
    if b.len() == 1 {
        return b[0].is_ascii_uppercase() || b[0].is_ascii_digit();
    }
    // F1..F24: `F([1-9]|1[0-9]|2[0-4])`, no leading zero.
    if b.first() == Some(&b'F')
        && b.len() >= 2
        && b[1..].iter().all(u8::is_ascii_digit)
        && let Ok(n) = key[1..].parse::<u8>()
    {
        return (1..=24).contains(&n) && key[1..].len() == n.to_string().len();
    }
    false
}

/// Parses `"Ctrl+Shift+M"`-style strings; `None` if invalid (the TypeScript returns `''` for "no
/// hotkey", which is also the default).
pub fn parse(s: &str) -> Option<Accelerator> {
    let raw = s.trim_matches(is_js_space);
    if raw.is_empty() || raw.encode_utf16().count() > MAX_LENGTH {
        return None;
    }
    let parts: Vec<&str> = raw.split('+').collect();
    let (key, mods) = parts.split_last()?;
    if !valid_key(key) {
        return None;
    }
    let mut seen = [false; 4];
    for m in mods {
        let i = MOD_ORDER.iter().position(|x| x == m)?;
        if seen[i] {
            return None;
        }
        seen[i] = true;
    }
    let is_fkey = key.starts_with('F') && key.len() >= 2;
    let real_modifier = seen[0] || seen[1] || seen[3];
    if !real_modifier && !is_fkey {
        return None;
    }
    Some(Accelerator {
        modifiers: MOD_ORDER
            .iter()
            .zip(seen)
            .filter(|(_, on)| *on)
            .map(|(m, _)| (*m).to_owned())
            .collect(),
        key: (*key).to_owned(),
    })
}

/// Canonical string form (`""` never occurs: an `Accelerator` is always valid).
pub fn format(a: &Accelerator) -> String {
    let mut out = String::new();
    for m in &a.modifiers {
        out.push_str(m);
        out.push('+');
    }
    out.push_str(&a.key);
    out
}

impl Accelerator {
    /// The XDG GlobalShortcuts `preferred_trigger` spelling (`CTRL+ALT+SHIFT+LOGO+<xkb keysym>`),
    /// used on Wayland where the portal treats the accelerator as a suggestion (DEV-15).
    pub fn portal_trigger(&self) -> String {
        let mut out = String::new();
        for m in &self.modifiers {
            out.push_str(match m.as_str() {
                "Ctrl" => "CTRL",
                "Alt" => "ALT",
                "Shift" => "SHIFT",
                _ => "LOGO",
            });
            out.push('+');
        }
        let k = self.key.as_str();
        out.push_str(&match k {
            "Space" => "space".to_owned(),
            "Up" | "Down" | "Left" | "Right" | "Home" | "End" | "Insert" | "Delete" => k.to_owned(),
            "PageUp" => "Prior".to_owned(),
            "PageDown" => "Next".to_owned(),
            _ if k.len() == 1 => k.to_ascii_lowercase(),
            _ => k.to_owned(), // F1..F24 keep their keysym name
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn fixture() -> serde_json::Value {
        let p =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/platform/accelerator.json");
        serde_json::from_slice(&std::fs::read(p).expect("fixture")).expect("json")
    }

    #[test]
    fn mumble_47_grammar_matches_the_typescript_exactly() {
        let f = fixture();
        let cases = f["cases"].as_array().unwrap();
        assert!(cases.len() > 300, "fixture is the generated cross product");
        for c in cases {
            let input = c["input"].as_str().unwrap();
            let want = c["output"].as_str().unwrap();
            let got = parse(input).map(|a| format(&a)).unwrap_or_default();
            assert_eq!(got, want, "input {input:?}");
        }
    }

    #[test]
    fn mumble_47_parse_is_idempotent_on_its_own_output() {
        for c in fixture()["cases"].as_array().unwrap() {
            let want = c["output"].as_str().unwrap();
            if !want.is_empty() {
                assert_eq!(format(&parse(want).unwrap()), want);
            }
        }
    }

    #[test]
    fn portal_trigger_spelling() {
        let a = parse("Shift+Ctrl+M").unwrap();
        assert_eq!(a.portal_trigger(), "CTRL+SHIFT+m");
        assert_eq!(
            parse("Super+PageDown").unwrap().portal_trigger(),
            "LOGO+Next"
        );
        assert_eq!(parse("F5").unwrap().portal_trigger(), "F5");
        assert_eq!(parse("Ctrl+Space").unwrap().portal_trigger(), "CTRL+space");
    }
}
