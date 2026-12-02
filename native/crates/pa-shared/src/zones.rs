//! `ZoneConfig` and the zone list (SHAREDLOGIC-39). TS: `shared/src/protocol.ts:148-178`.
//!
//! Message `{type: "zoneList", zones: ZoneConfig[], current: string}`. Every per-zone control
//! (rename, delete, admins, password, privacy, pets) belongs to the zones UI; only the shape and
//! the label rule are shared.

use serde::{Deserialize, Serialize};

/// A tile position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TilePos {
    /// Column.
    pub col: i32,
    /// Row.
    pub row: i32,
}

/// One zone. Unknown fields of a newer server are ignored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoneConfig {
    /// Zone id (matches `isZoneId` in practice).
    pub id: String,
    /// Display label in the zone switcher (a server-written string: shown through pa-text).
    pub label: String,
    /// Arrival tile (server use; the client never reads it).
    #[serde(default)]
    pub arrive: Option<TilePos>,
    /// Size of an un-pushed zone (server use).
    #[serde(default)]
    pub cols: Option<u32>,
    /// Size of an un-pushed zone (server use).
    #[serde(default)]
    pub rows: Option<u32>,
    /// `"<kind>_<variant>"` keys; `None` (absent or null) means all.
    #[serde(default)]
    pub pets: Option<Vec<String>>,
    /// Password-protected; the world client never prompts (it connects without `zonePassword`).
    #[serde(default)]
    pub locked: bool,
    /// Owner's user id (absent for an ownerless or builtin zone).
    #[serde(default)]
    pub owner_id: Option<String>,
    /// Visible in the list, entry refused to non-members.
    #[serde(default)]
    pub private: bool,
}

/// The switcher's label: the current zone's `label`, else its id (`find(...)?.label ?? id`).
pub fn switcher_label<'a>(zones: &'a [ZoneConfig], current: &'a str) -> &'a str {
    zones
        .iter()
        .find(|z| z.id == current)
        .map_or(current, |z| z.label.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_the_recorded_zone_list_shape() {
        let v = serde_json::json!([{"id":"uponu","label":"Uponu","locked":false,"pets":null,"future":1},
                                   {"id":"x","label":"X","arrive":{"col":1,"row":2},"ownerId":"bob","private":true}]);
        let z: Vec<ZoneConfig> = serde_json::from_value(v).unwrap();
        assert_eq!(z[0].pets, None);
        assert_eq!(z[1].arrive, Some(TilePos { col: 1, row: 2 }));
        assert_eq!(z[1].owner_id.as_deref(), Some("bob"));
        assert!(z[1].private);
        assert_eq!(switcher_label(&z, "uponu"), "Uponu");
        assert_eq!(switcher_label(&z, "nope"), "nope");
    }
}
