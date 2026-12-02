//! Placement behaviour resolvers (SHAREDLOGIC-18). TS: `furnitureCatalog.ts:254-373`.
//!
//! Pattern: the placement's override, else the catalog default, else the "does nothing" value.
//! `??` means "absent or null only", so an explicit `false` override wins.

use super::orient::{mirror_facing, turn_facing};
use super::{Action, CatalogEntry, PlacedFurniture};

/// `Direction.UP`.
const UP: i32 = 3;

/// `resolveCanSitOn(item, entry)`.
pub fn resolve_can_sit_on(item: &PlacedFurniture, entry: Option<&CatalogEntry>) -> bool {
    item.can_sit_on
        .or(entry.map(|e| e.can_sit_on))
        .unwrap_or(false)
}

/// `resolvePetCanSitOn(item, entry)`.
pub fn resolve_pet_can_sit_on(item: &PlacedFurniture, entry: Option<&CatalogEntry>) -> bool {
    item.pet_can_sit_on
        .or(entry.map(|e| e.pet_can_sit_on))
        .unwrap_or(false)
}

/// `resolveCanWalkOver(item, entry)`.
pub fn resolve_can_walk_over(item: &PlacedFurniture, entry: Option<&CatalogEntry>) -> bool {
    item.can_walk_over
        .or(entry.map(|e| e.can_walk_over))
        .unwrap_or(false)
}

/// `resolveBackgroundTiles(item, entry)`: the air rows at the top, as a row count.
pub fn resolve_background_tiles(item: &PlacedFurniture, entry: Option<&CatalogEntry>) -> i32 {
    match item.background_tiles {
        Some(b) if b.is_finite() => b as i32,
        _ => entry.map_or(0, |e| e.background_tiles as i32),
    }
}

/// `effectiveAction(item, entry)`: the placement's action, else the tile's, else none.
pub fn effective_action<'a>(
    item: &'a PlacedFurniture,
    entry: Option<&'a CatalogEntry>,
) -> Option<&'a Action> {
    item.action
        .as_ref()
        .or_else(|| entry.and_then(|e| e.action.as_ref()))
}

/// `resolveOnState(item, entry)`: the ON variant's art id when one is named and differs from the
/// placement's own id, else the placement's id.
pub fn resolve_on_state<'a>(item: &'a PlacedFurniture, entry: Option<&'a CatalogEntry>) -> &'a str {
    let s = item
        .on_state
        .as_deref()
        .or_else(|| entry.and_then(|e| e.on_state.as_deref()));
    match s {
        Some(s) if !s.is_empty() && s != item.id => s,
        _ => &item.id,
    }
}

/// `resolveSitFacing(item, entry)`: a literal `sitFacing` on the placement is returned as is (NOT
/// turned); otherwise the catalog's (default UP) is mirrored by the placement's flips and then
/// turned clockwise by its angle.
pub fn resolve_sit_facing(item: &PlacedFurniture, entry: Option<&CatalogEntry>) -> i32 {
    if let Some(f) = item.sit_facing {
        return f as i32;
    }
    let base = entry.and_then(|e| e.sit_facing).unwrap_or(UP);
    let mirrored = mirror_facing(
        base,
        item.flipped_horizontally == Some(true),
        item.flipped_vertically == Some(true),
    );
    turn_facing(mirrored, item.angle)
}

/// `isClickAction(a)`: whether clicking this furniture walks up and fires it. `raceGate` and
/// `raceStart` are not (the race fires them), `appliance` has its own approach path and
/// `talkingObject` is fired by the clock. A kind this build does not know IS a click action. The
/// server uses the same rule: a disagreement is a dead click or a walk to nothing.
pub fn is_click_action(a: Option<&Action>) -> bool {
    match a {
        None => false,
        Some(a) => !matches!(
            a.kind.as_str(),
            "raceGate" | "raceStart" | "appliance" | "talkingObject"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(f: impl FnOnce(&mut CatalogEntry)) -> CatalogEntry {
        let mut e = CatalogEntry {
            id: "E".into(),
            label: "E".into(),
            width: 16.0,
            height: 16.0,
            footprint_w: 1,
            footprint_h: 1,
            can_sit_on: false,
            sit_facing: None,
            pet_can_sit_on: false,
            can_walk_over: false,
            decal: false,
            background_tiles: 0,
            on_state: None,
            action: None,
        };
        f(&mut e);
        e
    }

    fn item(id: &str) -> PlacedFurniture {
        PlacedFurniture {
            id: id.into(),
            ..PlacedFurniture::default()
        }
    }

    #[test]
    fn an_explicit_false_override_wins() {
        let e = entry(|e| e.can_sit_on = true);
        let mut p = item("E");
        assert!(resolve_can_sit_on(&p, Some(&e)));
        p.can_sit_on = Some(false);
        assert!(!resolve_can_sit_on(&p, Some(&e)));
        assert!(!resolve_can_sit_on(&item("E"), None));
    }

    #[test]
    fn on_state_needs_a_different_id() {
        let e = entry(|e| e.on_state = Some("E_ON".into()));
        assert_eq!(resolve_on_state(&item("E"), Some(&e)), "E_ON");
        assert_eq!(resolve_on_state(&item("E_ON"), Some(&e)), "E_ON");
        let mut p = item("E");
        p.on_state = Some("E".into());
        assert_eq!(resolve_on_state(&p, Some(&e)), "E");
        assert_eq!(resolve_on_state(&item("E"), None), "E");
    }

    #[test]
    fn sit_facing_mirrors_then_turns_but_a_literal_is_final() {
        let e = entry(|e| e.sit_facing = Some(1));
        let mut p = item("E");
        p.flipped_horizontally = Some(true);
        assert_eq!(resolve_sit_facing(&p, Some(&e)), 2);
        p.angle = Some(90.0);
        assert_eq!(resolve_sit_facing(&p, Some(&e)), 0);
        p.sit_facing = Some(1.0);
        assert_eq!(resolve_sit_facing(&p, Some(&e)), 1);
        assert_eq!(resolve_sit_facing(&item("E"), None), 3);
    }

    #[test]
    fn click_actions() {
        let a = |k: &str| serde_json::from_value::<Action>(json!({"kind": k})).unwrap();
        assert!(!is_click_action(None));
        for k in ["raceGate", "raceStart", "appliance", "talkingObject"] {
            assert!(!is_click_action(Some(&a(k))), "{k}");
        }
        for k in ["meetingRoom", "iframe", "tvScreen", "somethingNew"] {
            assert!(is_click_action(Some(&a(k))), "{k}");
        }
    }
}
