//! The client's tile queries over the placement list (SHAREDLOGIC-22). TS: `OfficeScene.ts`
//! `isSeatTile`, `actionAt`, `applianceAt`, `meetingRoomNameAt`, `bubbleAnchorPoint`.
//!
//! All of them iterate the placement list AFTER the on-state overlay, in array order, and return
//! the first match. The PRIORITY of the click queries is a rule both sides must agree on
//! ([`tile_queries::click_target`]).

/// The queries.
pub mod tile_queries {
    use super::super::catalog::entry_for;
    use super::super::resolvers_impl::{
        effective_action, is_click_action, resolve_background_tiles, resolve_can_sit_on,
    };
    use super::super::{Action, Catalog, OfficeLayout, PlacedFurniture};

    /// Cell index of `(col, row)`, `None` outside the map.
    pub fn index(layout: &OfficeLayout, col: i32, row: i32) -> Option<usize> {
        if col < 0 || row < 0 || col as u32 >= layout.cols || row as u32 >= layout.rows {
            return None;
        }
        Some(row as usize * layout.cols as usize + col as usize)
    }

    /// An action anchor found by a click query: the ANCHOR of the placement (its top-left),
    /// not the clicked tile.
    #[derive(Debug, Clone, PartialEq)]
    pub struct Anchored<'a> {
        /// Anchor column.
        pub col: i32,
        /// Anchor row.
        pub row: i32,
        /// The action.
        pub action: &'a Action,
        /// The placement's name.
        pub name: Option<&'a str>,
    }

    fn covers(f: &PlacedFurniture, fw: u32, fh: u32, col: i32, row: i32) -> bool {
        f.col <= col && col < f.col + fw as i32 && f.row <= row && row < f.row + fh as i32
    }

    /// `isSeatTile(col, row)`: any placement that is a seat and whose footprint, EXCLUDING its
    /// background (air) rows, covers the tile.
    pub fn is_seat_tile(
        placements: &[PlacedFurniture],
        catalog: &Catalog,
        col: i32,
        row: i32,
    ) -> bool {
        placements.iter().any(|f| {
            let Some(entry) = entry_for(catalog, f) else {
                return false;
            };
            if !resolve_can_sit_on(f, Some(&entry)) {
                return false;
            }
            let bg = resolve_background_tiles(f, Some(&entry));
            f.col <= col
                && col < f.col + entry.footprint_w as i32
                && f.row + bg <= row
                && row < f.row + entry.footprint_h as i32
        })
    }

    /// `actionAt(col, row)`: the first placement whose FULL footprint (background rows included)
    /// covers the tile and whose effective action is a click action.
    pub fn action_at<'a>(
        placements: &'a [PlacedFurniture],
        catalog: &'a Catalog,
        col: i32,
        row: i32,
    ) -> Option<Anchored<'a>> {
        placements.iter().find_map(|f| {
            let entry = entry_for(catalog, f)?;
            if !covers(f, entry.footprint_w, entry.footprint_h, col, row) {
                return None;
            }
            let action = effective_action(f, catalog.get(&f.id))?;
            is_click_action(Some(action)).then_some(Anchored {
                col: f.col,
                row: f.row,
                action,
                name: f.name.as_deref(),
            })
        })
    }

    /// `applianceAt(col, row)`: the anchor of the first covering placement whose effective action
    /// is an `appliance`.
    pub fn appliance_at(
        placements: &[PlacedFurniture],
        catalog: &Catalog,
        col: i32,
        row: i32,
    ) -> Option<(i32, i32)> {
        placements.iter().find_map(|f| {
            let entry = entry_for(catalog, f)?;
            if !covers(f, entry.footprint_w, entry.footprint_h, col, row) {
                return None;
            }
            (effective_action(f, catalog.get(&f.id))?.kind == "appliance").then_some((f.col, f.row))
        })
    }

    /// `meetingRoomNameAt(col, row)`: `tileActions[row*cols + col]` when it is a `meetingRoom`.
    pub fn meeting_room_name_at(layout: &OfficeLayout, col: i32, row: i32) -> Option<&str> {
        let i = index(layout, col, row)?;
        let a = layout.tile_actions.as_ref()?.get(i)?.as_ref()?;
        (a.kind == "meetingRoom")
            .then(|| a.meeting_room_name())
            .flatten()
    }

    /// What a click on the world resolves to (`OfficeScene.ts:2247-2300`), in PRIORITY order.
    #[derive(Debug, Clone, PartialEq)]
    pub enum ClickTarget<'a> {
        /// Nothing to do (a second click of a double click on something clickable, or a single
        /// click on bare floor).
        Nothing,
        /// Toggle the conference at the ANCHOR; `name` is the action's `meetingRoomName`, else
        /// the placement's name.
        ToggleMeeting {
            /// Anchor column.
            col: i32,
            /// Anchor row.
            row: i32,
            /// The room name.
            name: Option<&'a str>,
        },
        /// Send `actionApproach {col, row}` (the anchor).
        ActionApproach {
            /// Anchor column.
            col: i32,
            /// Anchor row.
            row: i32,
        },
        /// Send `applianceApproach {col, row}` (the anchor).
        ApplianceApproach {
            /// Anchor column.
            col: i32,
            /// Anchor row.
            row: i32,
        },
        /// Send `playerSitAt {col, row}` (the CLICKED tile, not an anchor).
        SitAt {
            /// Clicked column.
            col: i32,
            /// Clicked row.
            row: i32,
        },
        /// Send `playerMove {col, row}` (double click on floor).
        Move {
            /// Clicked column.
            col: i32,
            /// Clicked row.
            row: i32,
        },
    }

    /// The left-click priority: a meeting-room action, any other action, an appliance, a seat,
    /// then (only on a double click) a move. `doubled` is the second click of a double click,
    /// which is swallowed when the tile holds an action, an appliance or a seat.
    pub fn click_target<'a>(
        placements: &'a [PlacedFurniture],
        catalog: &'a Catalog,
        col: i32,
        row: i32,
        doubled: bool,
    ) -> ClickTarget<'a> {
        let action = action_at(placements, catalog, col, row);
        let appliance = appliance_at(placements, catalog, col, row);
        let seat = is_seat_tile(placements, catalog, col, row);
        if doubled && (action.is_some() || appliance.is_some() || seat) {
            return ClickTarget::Nothing;
        }
        if let Some(a) = action {
            if a.action.kind == "meetingRoom" {
                return ClickTarget::ToggleMeeting {
                    col: a.col,
                    row: a.row,
                    name: a.action.meeting_room_name().or(a.name),
                };
            }
            return ClickTarget::ActionApproach {
                col: a.col,
                row: a.row,
            };
        }
        if let Some((c, r)) = appliance {
            return ClickTarget::ApplianceApproach { col: c, row: r };
        }
        if seat {
            return ClickTarget::SitAt { col, row };
        }
        if doubled {
            ClickTarget::Move { col, row }
        } else {
            ClickTarget::Nothing
        }
    }

    /// Anchor of a furniture speech bubble: the placement whose `col,row` equals the anchor;
    /// `x = (col + footprintW/2) * 16`, `y = row * 16 - 2`, `footprintW` from `entryFor`
    /// (default 1).
    pub fn furniture_bubble_anchor(
        placements: &[PlacedFurniture],
        catalog: &Catalog,
        col: i32,
        row: i32,
    ) -> (f64, f64) {
        let fw = placements
            .iter()
            .find(|f| f.col == col && f.row == row)
            .and_then(|f| entry_for(catalog, f))
            .map_or(1.0, |e| f64::from(e.footprint_w));
        (
            (f64::from(col) + fw / 2.0) * 16.0,
            f64::from(row) * 16.0 - 2.0,
        )
    }

    /// Anchor of a character speech bubble: `x = ch.x`, `y = ch.y + sit - headOff`, with
    /// `sit = 6` while typing and `headOff = 32 * h / 32` where `h` is the frame height the
    /// STORE reports ([`crate::templates::TemplateStore::character_size`], always 32 on the
    /// client). The drawn bubble itself uses the sheet frame height instead (3.27): keep both.
    pub fn character_bubble_anchor(x: f64, y: f64, typing: bool, store_h: u32) -> (f64, f64) {
        let sit = if typing { 6.0 } else { 0.0 };
        (x, y + sit - 32.0 * f64::from(store_h) / 32.0)
    }

    /// Hover and click hit box of a character: `cx = x`, `cy = y + sit`, inside iff
    /// `cx - w/2 <= wx <= cx + w/2` and `cy - 24*h/32 <= wy <= cy` (inclusive).
    pub fn character_hit(x: f64, y: f64, typing: bool, size: (u32, u32), wx: f64, wy: f64) -> bool {
        let cy = y + if typing { 6.0 } else { 0.0 };
        let (w, h) = (f64::from(size.0), f64::from(size.1));
        x - w / 2.0 <= wx && wx <= x + w / 2.0 && cy - 24.0 * h / 32.0 <= wy && wy <= cy
    }

    /// Lifetime of a chat bubble: `min(12000, max(5000, 2500 + len*55))` ms, `len` in UTF-16 units.
    pub fn bubble_lifetime_ms(text: &str) -> f64 {
        (2500.0 + crate::js::utf16_len(text) as f64 * 55.0).clamp(5000.0, 12000.0)
    }
}

#[cfg(test)]
mod tests {
    use super::tile_queries::*;
    use crate::layout::{Catalog, PlacedFurniture, default_layout};
    use serde_json::json;

    fn cat() -> Catalog {
        Catalog::from_message(&json!({"catalog": [
            {"id":"SOFA","label":"s","width":32,"height":32,"footprintW":2,"footprintH":2,"canSitOn":true,"backgroundTiles":1},
            {"id":"KIOSK","label":"k","width":16,"height":16,"footprintW":1,"footprintH":1,"action":{"kind":"iframe","url":"https://x"}},
            {"id":"COFFEE","label":"c","width":16,"height":16,"footprintW":1,"footprintH":1,"action":{"kind":"appliance","pose":"coffee"}},
            {"id":"ROOM","label":"r","width":16,"height":16,"footprintW":1,"footprintH":1,"action":{"kind":"meetingRoom","video":true}},
        ]})).unwrap()
    }

    fn at(id: &str, col: i32, row: i32) -> PlacedFurniture {
        PlacedFurniture {
            id: id.into(),
            col,
            row,
            ..PlacedFurniture::default()
        }
    }

    #[test]
    fn seat_tiles_exclude_the_air_rows_but_action_footprints_include_them() {
        let c = cat();
        let mut sofa = at("SOFA", 2, 2);
        sofa.action = None;
        let list = vec![sofa];
        assert!(!is_seat_tile(&list, &c, 2, 2));
        assert!(is_seat_tile(&list, &c, 3, 3));
        assert!(!is_seat_tile(&list, &c, 4, 3));
    }

    #[test]
    fn click_priority_and_the_double_click_rule() {
        let c = cat();
        let mut room = at("ROOM", 5, 5);
        room.name = Some("Standup".into());
        let list = vec![
            at("KIOSK", 1, 1),
            at("COFFEE", 3, 1),
            room,
            at("SOFA", 8, 8),
        ];
        assert_eq!(
            click_target(&list, &c, 1, 1, false),
            ClickTarget::ActionApproach { col: 1, row: 1 }
        );
        assert_eq!(
            click_target(&list, &c, 3, 1, false),
            ClickTarget::ApplianceApproach { col: 3, row: 1 }
        );
        assert_eq!(
            click_target(&list, &c, 5, 5, false),
            ClickTarget::ToggleMeeting {
                col: 5,
                row: 5,
                name: Some("Standup")
            }
        );
        assert_eq!(
            click_target(&list, &c, 9, 9, false),
            ClickTarget::SitAt { col: 9, row: 9 }
        );
        assert_eq!(click_target(&list, &c, 9, 9, true), ClickTarget::Nothing);
        assert_eq!(
            click_target(&list, &c, 0, 0, true),
            ClickTarget::Move { col: 0, row: 0 }
        );
        assert_eq!(click_target(&list, &c, 0, 0, false), ClickTarget::Nothing);
        let a = action_at(&list, &c, 1, 1).unwrap();
        assert_eq!((a.col, a.row, a.action.kind.as_str()), (1, 1, "iframe"));
        assert!(
            action_at(&list, &c, 3, 1).is_none(),
            "an appliance is not a click action"
        );
    }

    #[test]
    fn meeting_room_names_come_from_the_tile_actions() {
        let mut l = default_layout();
        let mut actions = vec![None; l.cell_count()];
        actions[2 * 20 + 3] = serde_json::from_value(
            json!({"kind":"meetingRoom","video":true,"meetingRoomName":"M1"}),
        )
        .unwrap();
        actions[2 * 20 + 4] = serde_json::from_value(json!({"kind":"portal"})).unwrap();
        l.tile_actions = Some(actions);
        assert_eq!(meeting_room_name_at(&l, 3, 2), Some("M1"));
        assert_eq!(meeting_room_name_at(&l, 4, 2), None);
        assert_eq!(meeting_room_name_at(&l, -1, 2), None);
        assert_eq!(meeting_room_name_at(&l, 20, 2), None);
    }

    #[test]
    fn overlay_geometry() {
        assert_eq!(
            character_bubble_anchor(100.0, 200.0, true, 32),
            (100.0, 174.0)
        );
        assert_eq!(
            character_bubble_anchor(100.0, 200.0, false, 32),
            (100.0, 168.0)
        );
        assert!(character_hit(100.0, 200.0, false, (16, 32), 108.0, 200.0));
        assert!(!character_hit(100.0, 200.0, false, (16, 32), 108.1, 200.0));
        assert!(character_hit(100.0, 200.0, false, (16, 32), 100.0, 176.0));
        assert!(!character_hit(100.0, 200.0, false, (16, 32), 100.0, 175.9));
        assert_eq!(bubble_lifetime_ms("hi"), 5000.0);
        assert_eq!(bubble_lifetime_ms(&"x".repeat(1000)), 12000.0);
        assert_eq!(bubble_lifetime_ms(&"x".repeat(100)), 8000.0);
        let c = cat();
        assert_eq!(
            furniture_bubble_anchor(&[at("SOFA", 4, 4)], &c, 4, 4),
            (80.0, 62.0)
        );
        assert_eq!(furniture_bubble_anchor(&[], &c, 4, 4), (72.0, 62.0));
    }
}
