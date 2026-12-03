//! The furniture behaviour properties, defined once — port of
//! `server/src/tiled/furnitureProps.ts`.
//!
//! A FurnitureTile spells out every property, defaults included, so opening a tile in Tiled
//! shows the whole set. A FurnitureObject carries only what it overrides, because there absence
//! is the data: a bool has two states and "whatever the type says" is the third.

use pa_world::layout::PlacedFurniture;
use serde_json::{Map, Value};

/// One tile property with the value meaning "behaves like the plainest possible object".
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileProp {
    pub name: &'static str,
    pub default: PropDefault,
    /// An enum of `Pixels.tiled-project`, so Tiled offers a dropdown.
    pub property_type: Option<&'static str>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PropDefault {
    Str(&'static str),
    Bool(bool),
    Int(i64),
}

const fn p(name: &'static str, default: PropDefault, property_type: Option<&'static str>) -> TileProp {
    TileProp {
        name,
        default,
        property_type,
    }
}

/// `FURNITURE_TILE_PROPS`: what the sync script stamps onto every furniture tile.
pub const FURNITURE_TILE_PROPS: &[TileProp] = &[
    p("label", PropDefault::Str(""), None),
    p("canSitOn", PropDefault::Bool(false), None),
    p("sitFacing", PropDefault::Str(""), Some("SitFacing")),
    p("petCanSitOn", PropDefault::Bool(false), None),
    p("canWalkOver", PropDefault::Bool(false), None),
    p("backgroundTiles", PropDefault::Int(0), None),
    p("onState", PropDefault::Str(""), None),
    p("actionKind", PropDefault::Str(""), Some("ActionKind")),
    p("actionVideo", PropDefault::Bool(false), None),
    p("actionUrl", PropDefault::Str(""), None),
    p("actionPose", PropDefault::Str(""), Some("ApplianceKind")),
    // Belongs to the action (any meetingRoom carrier can name the room).
    p("meetingRoomName", PropDefault::Str(""), None),
    // Where a television's glass is, read only by the `tvScreen` action.
    p("actionScreen", PropDefault::Str(""), None),
];

/// `sitFacingFromLetter`: compass letters as authored → the engine's `Direction` number
/// (0 down, 1 left, 2 right, 3 up).
pub fn sit_facing_from_letter(value: Option<&Value>) -> Option<u8> {
    match value?.as_str()? {
        "N" => Some(3),
        "E" => Some(2),
        "S" => Some(0),
        "W" => Some(1),
        _ => None,
    }
}

/// What a FurnitureTile declares (`furnitureBehaviourFromTile`) — sparse: absent/empty is left
/// out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TileBehaviour {
    pub can_sit_on: Option<bool>,
    pub sit_facing: Option<u8>,
    pub pet_can_sit_on: Option<bool>,
    pub can_walk_over: Option<bool>,
    pub background_tiles: Option<f64>,
    pub on_state: Option<String>,
}

pub fn furniture_behaviour_from_tile(props: &Map<String, Value>) -> TileBehaviour {
    let yes = |k: &str| (props.get(k) == Some(&Value::Bool(true))).then_some(true);
    TileBehaviour {
        can_sit_on: yes("canSitOn"),
        sit_facing: sit_facing_from_letter(props.get("sitFacing")),
        pet_can_sit_on: yes("petCanSitOn"),
        can_walk_over: yes("canWalkOver"),
        background_tiles: props
            .get("backgroundTiles")
            .and_then(Value::as_f64)
            .filter(|n| *n > 0.0),
        on_state: props
            .get("onState")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
    }
}

/// `furnitureBehaviourFromObject`: a placement's own overrides, applied onto `item`. Booleans
/// count when present, `true` or `false` — a bool the mapper wrote on this object is an answer.
/// (`backgroundTiles` is any number there; this port truncates it to the layout's integer.)
pub fn apply_furniture_behaviour_from_object(item: &mut PlacedFurniture, props: &Map<String, Value>) {
    if let Some(Value::Bool(b)) = props.get("canSitOn") {
        item.can_sit_on = Some(*b);
    }
    if let Some(f) = sit_facing_from_letter(props.get("sitFacing")) {
        item.sit_facing = Some(f);
    }
    if let Some(Value::Bool(b)) = props.get("petCanSitOn") {
        item.pet_can_sit_on = Some(*b);
    }
    if let Some(Value::Bool(b)) = props.get("canWalkOver") {
        item.can_walk_over = Some(*b);
    }
    if let Some(n) = props.get("backgroundTiles").and_then(Value::as_f64) {
        item.background_tiles = Some(n as i32);
    }
    if let Some(s) = props.get("onState").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        item.on_state = Some(s.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn object_overrides_are_present_or_not() {
        let mut item = PlacedFurniture::default();
        let props = json!({"canSitOn": false, "sitFacing": "W", "onState": "", "backgroundTiles": 0});
        apply_furniture_behaviour_from_object(&mut item, props.as_object().unwrap());
        assert_eq!(item.can_sit_on, Some(false));
        assert_eq!(item.sit_facing, Some(1));
        assert_eq!(item.on_state, None);
        assert_eq!(item.background_tiles, Some(0));
        assert_eq!(item.pet_can_sit_on, None);
    }

    #[test]
    fn tile_defaults_are_sparse() {
        let props = json!({"canSitOn": false, "petCanSitOn": true, "backgroundTiles": 0, "sitFacing": "S"});
        let b = furniture_behaviour_from_tile(props.as_object().unwrap());
        assert_eq!(b.can_sit_on, None);
        assert_eq!(b.pet_can_sit_on, Some(true));
        assert_eq!(b.background_tiles, None);
        assert_eq!(b.sit_facing, Some(0));
    }
}
