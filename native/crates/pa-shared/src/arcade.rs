//! Arcade catalog parser (SHAREDLOGIC-06). TS: `shared/src/arcade/games.ts:41-67`.

use serde_json::Value;

use crate::js;

/// Which emulator runs a game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Emulator {
    /// js-dos (DOS games).
    Jsdos,
    /// EmulatorJS (libretro cores).
    EmulatorJs,
}

impl Emulator {
    /// The wire string.
    pub fn as_str(self) -> &'static str {
        match self {
            Emulator::Jsdos => "jsdos",
            Emulator::EmulatorJs => "emulatorjs",
        }
    }
}

/// One game of the catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArcadeGame {
    /// Game id (trimmed, unique in the list).
    pub id: String,
    /// File name (trimmed).
    pub file: String,
    /// Emulator.
    pub emulator: Emulator,
    /// Title, NOT trimmed; the id when the title is missing or empty.
    pub title: String,
    /// Blurb, `""` when missing.
    pub blurb: String,
    /// Version, absent (not null) when missing.
    pub version: Option<String>,
    /// `multiplayer === true`.
    pub multiplayer: bool,
    /// At least 1.
    pub max_players: u32,
    /// Libretro core, absent when missing.
    pub core: Option<String>,
}

/// `parseArcadeCatalog(raw)`: the `games` array of `GET {origin}/arcade/catalog`. A non-array is
/// `[]`; a malformed entry or a duplicate id is skipped; never panics. `Number.isFinite` takes
/// the raw JSON value, so a numeric string `"4"` is NOT finite and gives 1.
pub fn parse_catalog(raw: &Value) -> Vec<ArcadeGame> {
    let Some(list) = raw.as_array() else {
        return Vec::new();
    };
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for r in list {
        let Some(o) = r.as_object() else { continue };
        let text = |k: &str| o.get(k).and_then(Value::as_str);
        let id = text("id").map_or("", js::trim).to_owned();
        let file = text("file").map_or("", js::trim).to_owned();
        let emulator = match text("emulator") {
            Some("jsdos") => Emulator::Jsdos,
            Some("emulatorjs") => Emulator::EmulatorJs,
            _ => continue,
        };
        if id.is_empty() || file.is_empty() || seen.contains(&id) {
            continue;
        }
        seen.push(id.clone());
        let max_players = match o.get("maxPlayers").and_then(Value::as_f64) {
            Some(n) if n.is_finite() => js::max(1.0, n.floor()) as u32,
            _ => 1,
        };
        out.push(ArcadeGame {
            title: text("title")
                .filter(|t| !t.is_empty())
                .map_or_else(|| id.clone(), str::to_owned),
            blurb: text("blurb").unwrap_or("").to_owned(),
            version: text("version").map(str::to_owned),
            multiplayer: o.get("multiplayer") == Some(&Value::Bool(true)),
            max_players,
            core: text("core").map(str::to_owned),
            id,
            file,
            emulator,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_and_dedups() {
        let v = json!([
            {"id":" a ","file":"f.zip","emulator":"jsdos","maxPlayers":"4"},
            {"id":"a","file":"g.zip","emulator":"jsdos"},
            {"id":"b","file":"f","emulator":"x"},
            {"id":"c","file":"f","emulator":"emulatorjs","title":"  ","maxPlayers":2.9,"multiplayer":true,"core":"nes"},
            null, 5, "x"
        ]);
        let g = parse_catalog(&v);
        assert_eq!(g.len(), 2);
        assert_eq!(
            (g[0].id.as_str(), g[0].title.as_str(), g[0].max_players),
            ("a", "a", 1)
        );
        assert_eq!(
            (g[1].title.as_str(), g[1].max_players, g[1].multiplayer),
            ("  ", 2, true)
        );
        assert_eq!(g[1].core.as_deref(), Some("nes"));
        assert!(parse_catalog(&json!({})).is_empty());
    }
}
