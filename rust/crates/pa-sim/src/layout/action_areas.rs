//! `shared/src/office/layout/actionAreas.ts`: meeting-room tiles flood-filled into areas, and
//! the identity rule — areas that agree about name and video are ONE call even when apart.

use std::collections::HashMap;

use pa_world::layout::{Action, Layout};

use crate::protocol::meeting_slug;

/// `ActionAreaMap`.
#[derive(Clone, Debug, Default)]
pub struct ActionAreaMap {
    pub ids: Vec<i32>,
    pub anchors: Vec<(i32, i32)>,
}

/// `MeetingAreaIdentity`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeetingAreaIdentity {
    pub anchor: (i32, i32),
    pub canonical: (i32, i32),
    pub name: String,
    pub slug: String,
    pub video: bool,
}

fn meeting_of(a: Option<&Action>) -> Option<(Option<&str>, bool)> {
    match a {
        Some(Action::MeetingRoom {
            video,
            meeting_room_name,
        }) => Some((meeting_room_name.as_deref(), *video)),
        _ => None,
    }
}

/// `computeActionAreas`: 4-connected flood fill over meeting tiles of one identity, raster order.
pub fn compute_action_areas(layout: &Layout) -> ActionAreaMap {
    let (cols, rows) = (layout.cols, layout.rows);
    let n = (cols.max(0) * rows.max(0)) as usize;
    let mut ids = vec![-1; n];
    let mut anchors = Vec::new();
    let acts = layout.tile_actions();
    if acts.is_empty() {
        return ActionAreaMap { ids, anchors };
    }
    let at = |i: usize| meeting_of(acts.get(i).and_then(Option::as_ref));
    let mut stack: Vec<usize> = Vec::new();
    for start in 0..n {
        let Some(identity) = at(start) else { continue };
        if ids[start] != -1 {
            continue;
        }
        let id = anchors.len() as i32;
        anchors.push((start as i32 % cols, start as i32 / cols));
        ids[start] = id;
        stack.push(start);
        while let Some(i) = stack.pop() {
            let (c, r) = (i as i32 % cols, i as i32 / cols);
            let neighbors = [
                if r > 0 { i as i64 - cols as i64 } else { -1 },
                if r < rows - 1 { (i + cols as usize) as i64 } else { -1 },
                if c > 0 { i as i64 - 1 } else { -1 },
                if c < cols - 1 { i as i64 + 1 } else { -1 },
            ];
            for nb in neighbors {
                if nb < 0 {
                    continue;
                }
                let nb = nb as usize;
                // Identity is name + (video === true); a missing name is ''.
                if ids[nb] == -1
                    && let Some(other) = at(nb)
                    && other.0.unwrap_or("") == identity.0.unwrap_or("")
                    && other.1 == identity.1
                {
                    ids[nb] = id;
                    stack.push(nb);
                }
            }
        }
    }
    ActionAreaMap { ids, anchors }
}

/// `actionAreaIdAt`.
pub fn action_area_id_at(map: &ActionAreaMap, cols: i32, rows: i32, col: i32, row: i32) -> Option<i32> {
    if col < 0 || col >= cols || row < 0 || row >= rows {
        return None;
    }
    let id = *map.ids.get((row * cols + col) as usize)?;
    (id >= 0).then_some(id)
}

/// `actionAreaAnchor`.
pub fn action_area_anchor(map: &ActionAreaMap, area_id: i32) -> Option<(i32, i32)> {
    map.anchors.get(usize::try_from(area_id).ok()?).copied()
}

/// The key of `meetingCanonicalAnchors`: `"<slug> <0|1>"`.
pub fn canonical_key(slug: &str, video: bool) -> String {
    format!("{slug} {}", if video { 1 } else { 0 })
}

/// `meetingCanonicalAnchors`: per named call, its raster-first tile across every area.
///
/// `video !== false` in TypeScript treats an ABSENT flag as video; `pa_world` stores the flag as
/// a plain bool (absent → false), and every importer writes it explicitly, so the two agree on
/// every stored map.
pub fn meeting_canonical_anchors(layout: &Layout) -> HashMap<String, (i32, i32)> {
    let mut out = HashMap::new();
    for (i, a) in layout.tile_actions().iter().enumerate() {
        let Some((name, video)) = meeting_of(a.as_ref()) else {
            continue;
        };
        let slug = meeting_slug(name);
        if slug.is_empty() {
            continue;
        }
        out.entry(canonical_key(&slug, video))
            .or_insert((i as i32 % layout.cols, i as i32 / layout.cols));
    }
    out
}

/// `meetingAreaAt`: which call a tile belongs to.
pub fn meeting_area_at(
    layout: &Layout,
    areas: &ActionAreaMap,
    col: i32,
    row: i32,
    canonicals: &HashMap<String, (i32, i32)>,
) -> Option<MeetingAreaIdentity> {
    let area_id = action_area_id_at(areas, layout.cols, layout.rows, col, row)?;
    let anchor = action_area_anchor(areas, area_id)?;
    let (name, video) = meeting_of(layout.tile_action(anchor.0, anchor.1))?;
    let name = name.unwrap_or("").to_owned();
    let slug = meeting_slug(Some(&name));
    if slug.is_empty() {
        return Some(MeetingAreaIdentity {
            anchor,
            canonical: anchor,
            name,
            slug,
            video,
        });
    }
    let canonical = canonicals.get(&canonical_key(&slug, video)).copied().unwrap_or(anchor);
    Some(MeetingAreaIdentity {
        anchor,
        canonical,
        name,
        slug,
        video,
    })
}
