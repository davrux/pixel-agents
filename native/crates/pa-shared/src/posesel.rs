//! Pose selection and the tool taxonomy (SHAREDLOGIC-29). TS: `engine/characters` (`getCharacterPose`),
//! `engine/pets` (`petPose`), `toolUtils.ts`.

use std::collections::HashSet;

use crate::enums::ApplianceKind;

/// `petPose(pet)`: the pose drawn for a synced pet state. `scuffle` is `idle` (the cloud is drawn
/// between the two animals, so a client whose cloud art failed shows two animals standing);
/// `win` bobs on the talk frames and `lose` sits; anything else (idle, spawn, despawn, unknown)
/// is `idle`.
pub fn pet_pose(state: &str) -> &'static str {
    match state {
        "wander" => "walk",
        "sit" => "sit",
        "drink" => "drink",
        "feed" => "feed",
        "talk" => "talk",
        "win" => "talk",
        "lose" => "sit",
        _ => "idle",
    }
}

/// Provider capabilities (module state in the TS: `readingTools`, `subagentToolNames`), replaced
/// wholesale by the `providerCapabilities` message, initially empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolCaps {
    /// Tools whose use draws the `reading` pose.
    pub reading_tools: HashSet<String>,
    /// Tool names that start a sub-agent.
    pub subagent_tool_names: HashSet<String>,
}

impl ToolCaps {
    /// Reads `{readingTools:[...], subagentToolNames:[...]}`; a missing or malformed list is empty.
    pub fn from_message(v: &serde_json::Value) -> ToolCaps {
        let set = |key: &str| {
            v.get(key)
                .and_then(serde_json::Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|s| s.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default()
        };
        ToolCaps {
            reading_tools: set("readingTools"),
            subagent_tool_names: set("subagentToolNames"),
        }
    }

    /// `isReadingToolName(n)`: a string that is in the set (exact, case-sensitive).
    pub fn is_reading_tool_name(&self, name: Option<&str>) -> bool {
        name.is_some_and(|n| self.reading_tools.contains(n))
    }

    /// `isSubagentToolName(n)`.
    pub fn is_subagent_tool_name(&self, name: Option<&str>) -> bool {
        name.is_some_and(|n| self.subagent_tool_names.contains(n))
    }
}

/// `getCharacterPose(ch, appliance?)`: the FALLBACK pose, used only when the synced `pose` is
/// absent (the client always has one, so this is defensive). `state` walk is `walk`, sit is
/// `sit`, type is `reading` when the tool is a reading tool else `typing`, and idle is the
/// appliance's pose when the character stands at a point and an appliance is known, else `idle`.
pub fn character_pose(
    state: &str,
    current_tool: Option<&str>,
    at_point: bool,
    appliance: Option<ApplianceKind>,
    caps: &ToolCaps,
) -> &'static str {
    match state {
        "walk" => "walk",
        "sit" => "sit",
        "type" => {
            if caps.is_reading_tool_name(current_tool) {
                "reading"
            } else {
                "typing"
            }
        }
        _ => match (at_point, appliance) {
            (true, Some(a)) => a.pose(),
            _ => "idle",
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn caps() -> ToolCaps {
        ToolCaps::from_message(
            &json!({"readingTools":["Read","Grep","Glob","WebFetch","WebSearch"],"subagentToolNames":["Task","Agent"]}),
        )
    }

    #[test]
    fn pet_poses() {
        assert_eq!(pet_pose("wander"), "walk");
        assert_eq!(pet_pose("scuffle"), "idle");
        assert_eq!(pet_pose("win"), "talk");
        assert_eq!(pet_pose("lose"), "sit");
        assert_eq!(pet_pose("despawn"), "idle");
        assert_eq!(pet_pose("nonsense"), "idle");
    }

    #[test]
    fn tool_taxonomy() {
        let c = caps();
        assert!(c.is_reading_tool_name(Some("Read")));
        assert!(!c.is_reading_tool_name(Some("read")));
        assert!(!c.is_reading_tool_name(Some("Read ")));
        assert!(!c.is_reading_tool_name(None));
        assert!(c.is_subagent_tool_name(Some("Agent")));
        assert!(!ToolCaps::default().is_reading_tool_name(Some("Read")));
    }

    #[test]
    fn character_fallback_pose() {
        let c = caps();
        assert_eq!(
            character_pose("type", Some("Grep"), false, None, &c),
            "reading"
        );
        assert_eq!(
            character_pose("type", None, false, Some(ApplianceKind::Drink), &c),
            "typing"
        );
        assert_eq!(
            character_pose("idle", None, true, Some(ApplianceKind::Coffee), &c),
            "coffee"
        );
        assert_eq!(character_pose("idle", None, true, None, &c), "idle");
        assert_eq!(
            character_pose("idle", None, false, Some(ApplianceKind::Coffee), &c),
            "idle"
        );
    }
}
