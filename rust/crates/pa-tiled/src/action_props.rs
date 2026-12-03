//! The Tiled properties an [`Action`] is read from — port of `server/src/tiled/actionProps.ts`.
//!
//! Shared by tile definitions (the catalog default) and placed objects/ActionAreas (the
//! override), so both use the same fields and the same parsing.

use pa_world::layout::{Action, ApplianceKind};
use serde_json::{Map, Value};

use crate::{js, shared};

/// A Tiled property list as a name → value bag (`PropBag`); a later duplicate wins.
pub fn prop_bag(properties: Option<&Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for p in properties.and_then(Value::as_array).into_iter().flatten() {
        let name = js::to_string(p.get("name"));
        // A property with no value reads as `undefined` there: as if absent.
        match p.get("value") {
            Some(v) => out.insert(name, v.clone()),
            None => out.remove(&name),
        };
    }
    out
}

/// `actionFromProps`: `<prefix>Kind` plus the payload fields of that kind, or `None`.
///
/// One divergence the typed `Action` forces: an appliance whose `Pose` names no known
/// [`ApplianceKind`] becomes [`Action::Unknown`] instead of carrying the unknown string. The
/// write path's sanitizer drops both alike, so a saved map is the same either way.
pub fn action_from_props(props: &Map<String, Value>, prefix: &str) -> Option<Action> {
    let get = |suffix: &str| props.get(&format!("{prefix}{suffix}"));
    let kind = get("Kind")?.as_str()?;
    let index = |v: Option<&Value>| js::number_or_zero(v).floor().max(0.0) as u32;
    Some(match kind {
        "meetingRoom" => {
            // Trimmed and capped on the way in too, so a hand-edited map cannot put a 4 KB title
            // on a call window.
            let name = shared::clean_name(props.get("meetingRoomName"), shared::MAX_NAME_LEN);
            Action::MeetingRoom {
                video: get("Video") == Some(&Value::Bool(true)),
                meeting_room_name: (!name.is_empty()).then_some(name),
            }
        }
        "meetingManager" => Action::MeetingManager,
        "arcade" => Action::Arcade,
        "timeClock" => Action::TimeClock,
        "petScores" => Action::PetScores,
        "portal" => Action::Portal,
        "toggle" => Action::Toggle,
        "spawnPoint" => Action::SpawnPoint,
        "talkingObject" => Action::TalkingObject,
        // A gate's number and a grid slot's order are the payload; both default to 0.
        "raceGate" => Action::RaceGate {
            gate: index(get("Gate")),
        },
        "raceFinish" => Action::RaceFinish,
        "raceRecords" => Action::RaceRecords,
        "raceStart" => Action::RaceStart {
            slot: index(get("Slot")),
            // Degrees, 0 = east; absent means "work it out from the gates".
            dir: if get("Dir").is_none() {
                -1.0
            } else {
                js::number_or_zero(get("Dir")).floor()
            },
        },
        // Absent or malformed glass is "the whole piece".
        "tvScreen" => Action::TvScreen {
            screen: shared::parse_tv_screen_rect(get("Screen")),
        },
        "iframe" => Action::Iframe {
            url: get("Url").and_then(Value::as_str).unwrap_or_default().to_owned(),
        },
        "appliance" => match get("Pose").and_then(Value::as_str) {
            None | Some("coffee") => Action::Appliance {
                pose: ApplianceKind::Coffee,
            },
            Some("drink") => Action::Appliance {
                pose: ApplianceKind::Drink,
            },
            Some("pet_feed") => Action::Appliance {
                pose: ApplianceKind::PetFeed,
            },
            Some(_) => Action::Unknown,
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn bag(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn kinds_and_payloads() {
        assert_eq!(action_from_props(&bag(json!({})), "action"), None);
        assert_eq!(action_from_props(&bag(json!({"actionKind":"nope"})), "action"), None);
        assert_eq!(
            action_from_props(
                &bag(json!({"actionKind":"meetingRoom","actionVideo":true,"meetingRoomName":"  Stand  up "})),
                "action"
            ),
            Some(Action::MeetingRoom {
                video: true,
                meeting_room_name: Some("Stand up".into())
            })
        );
        assert_eq!(
            action_from_props(&bag(json!({"actionKind":"raceStart","actionSlot":"2.7"})), "action"),
            Some(Action::RaceStart { slot: 2, dir: -1.0 })
        );
        assert_eq!(
            action_from_props(&bag(json!({"actionKind":"raceGate","actionGate":-3})), "action"),
            Some(Action::RaceGate { gate: 0 })
        );
        assert_eq!(
            action_from_props(&bag(json!({"actionKind":"appliance","actionPose":""})), "action"),
            Some(Action::Unknown)
        );
        assert_eq!(
            action_from_props(&bag(json!({"actionKind":"appliance"})), "action"),
            Some(Action::Appliance {
                pose: ApplianceKind::Coffee
            })
        );
        assert_eq!(
            action_from_props(&bag(json!({"actionKind":"iframe"})), "action"),
            Some(Action::Iframe { url: String::new() })
        );
    }
}
