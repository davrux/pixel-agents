//! Pose to sheet column, the shared half of `sprites/poseFrames.ts` (SHAREDLOGIC-25), including
//! `POSE_FALLBACK` and the borrow chain.
//!
//! Poses are strings, not the closed [`crate::enums::CharacterPose`]: a pet pose (`feed`,
//! `talk`) or an unknown one resolves through the same chain, and `""` is just another unknown.

use crate::js;
use crate::spec::{CharacterSpec, Play, default_character_spec};

/// Where a pose's frame comes from: a sheet column, and whether the renderer must draw the stand
/// column shifted down (`sit` on a sheet with no sit track).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PoseCell {
    /// Sheet column.
    pub col: u32,
    /// Draw the stand column lower, clipped to the frame (see [`synth_sit_dy`]).
    pub synth_sit: bool,
}

/// `sheetRowForDir(dir)`: UP is row 1, RIGHT 2, LEFT 3 and anything else (DOWN, unknown) 0.
/// `Direction` numbers are NOT row numbers.
pub fn sheet_row_for_dir(dir: i32) -> u32 {
    match dir {
        3 => 1,
        2 => 2,
        1 => 3,
        _ => 0,
    }
}

/// The sheet row a direction is cut from and whether it must be mirrored: a three-row legacy
/// sheet draws `left` as the horizontally mirrored `right` row (`sheetStore.ts:85-107`).
pub fn cell_source_row(dir: i32, rows_present: u32) -> (u32, bool) {
    let want = sheet_row_for_dir(dir);
    let mirror = want == 3 && rows_present < 4;
    let src = if mirror {
        2
    } else {
        want.min(rows_present.saturating_sub(1))
    };
    (src, mirror)
}

/// `max(1, floor(bitmapWidth / frameW))`: columns a registered sheet has (`sheetStore.ts:48`).
pub fn sheet_columns(bitmap_width: u32, frame_w: u32) -> u32 {
    (bitmap_width / frame_w.max(1)).max(1)
}

/// How far the synthesised sit frame shifts down: `max(2, round(frameH * 0.28))`.
pub fn synth_sit_dy(frame_h: u32) -> u32 {
    (js::math_round(f64::from(frame_h) * 0.28) as u32).max(2)
}

/// The slot a track name resolves to: `(start, count, play)`. A duplicate name's LAST track
/// wins, yet offsets accumulate over both.
fn slot(spec: &CharacterSpec, name: &str) -> Option<(u32, u32, Play)> {
    let mut off = 0u32;
    let mut found = None;
    for t in &spec.tracks {
        if t.name == name {
            found = Some((off, t.frames, t.play));
        }
        off = off.saturating_add(t.frames);
    }
    found
}

/// `standColumn(spec)`: the walk track's second column (or its only one), else column 1.
pub fn stand_column(spec: &CharacterSpec) -> u32 {
    match slot(spec, "walk") {
        Some((start, count, _)) => start + 1.min(count.saturating_sub(1)),
        None => 1,
    }
}

/// `sequence(slot, available)`: the columns a slot plays, cut to the sheet's width; `None` when
/// the slot is missing or entirely off the sheet. Ping-pong goes there and back
/// (`0,1,2` becomes `0,1,2,1`) once it has more than two columns.
fn sequence(slot: Option<(u32, u32, Play)>, available: u32) -> Option<Vec<u32>> {
    let (start, count, play) = slot?;
    let mut cols: Vec<u32> = (0..count)
        .map(|i| start + i)
        .take_while(|&c| c < available)
        .collect();
    if cols.is_empty() {
        return None;
    }
    if play == Play::PingPong && cols.len() > 2 {
        for i in (1..=cols.len() - 2).rev() {
            cols.push(cols[i]);
        }
    }
    Some(cols)
}

/// `POSE_FALLBACK`: a pose with no art of its own borrows from this one. Only the ART is
/// borrowed, never the cadence.
pub fn pose_fallback(pose: &str) -> Option<&'static str> {
    match pose {
        "drink" => Some("coffee"),
        "feed" => Some("drink"),
        _ => None,
    }
}

/// `poseChain(pose)`: the pose, then what it borrows from (cycle-safe), with `idle` appended when
/// the chain does not already contain it. The walk stops at an EMPTY name, so `""` gives just
/// `["idle"]` and, because every resolver skips the first entry, the stand column rather than the
/// idle track: the TS behaviour, kept because the server never sends an empty pose.
pub fn pose_chain(pose: &str) -> Vec<&str> {
    let mut chain: Vec<&str> = Vec::new();
    let mut cur = Some(pose);
    while let Some(name) = cur.filter(|n| !n.is_empty() && !chain.contains(n)) {
        chain.push(name);
        cur = pose_fallback(name);
    }
    if !chain.contains(&"idle") {
        chain.push("idle");
    }
    chain
}

fn wrap(cols: &[u32], frame: i64) -> u32 {
    let len = cols.len() as i64;
    cols[frame.rem_euclid(len) as usize]
}

fn stand(spec: &CharacterSpec, available: u32) -> u32 {
    stand_column(spec).min(available.saturating_sub(1))
}

/// `poseFrame(spec, pose, frame, available)`: `available` is the number of columns the sheet
/// really has (0 for no sheet) and `frame` may be negative or any integer. `sit` resolves BEFORE
/// the chain, otherwise a sheet with an idle track would hand a seated character its standing
/// frames. `None` for the spec means the default character spec.
pub fn pose_frame(
    spec: Option<&CharacterSpec>,
    pose: &str,
    frame: i64,
    available: u32,
) -> PoseCell {
    let s = spec.unwrap_or_else(|| default_character_spec());
    if let Some(own) = sequence(slot(s, pose), available) {
        return PoseCell {
            col: wrap(&own, frame),
            synth_sit: false,
        };
    }
    if pose == "sit" {
        return PoseCell {
            col: stand(s, available),
            synth_sit: true,
        };
    }
    for name in pose_chain(pose).into_iter().skip(1) {
        if let Some(b) = sequence(slot(s, name), available) {
            return PoseCell {
                col: wrap(&b, frame),
                synth_sit: false,
            };
        }
    }
    PoseCell {
        col: stand(s, available),
        synth_sit: false,
    }
}

/// `posePlaybackLength(spec, pose, available)`: how many frames the pose plays. Walks the same
/// chain as [`pose_frame`], so the frame counter and the drawn column cannot drift apart.
pub fn pose_playback_length(spec: Option<&CharacterSpec>, pose: &str, available: u32) -> u32 {
    let s = spec.unwrap_or_else(|| default_character_spec());
    if let Some(own) = sequence(slot(s, pose), available) {
        return own.len() as u32;
    }
    if pose == "sit" {
        return 1;
    }
    for name in pose_chain(pose).into_iter().skip(1) {
        if let Some(b) = sequence(slot(s, name), available) {
            return b.len() as u32;
        }
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::pet_sprite_spec;

    fn cols(spec: &CharacterSpec, pose: &str, avail: u32, n: i64) -> Vec<u32> {
        (0..n)
            .map(|f| pose_frame(Some(spec), pose, f, avail).col)
            .collect()
    }

    #[test]
    fn recorded_vectors_of_8_3() {
        let d = default_character_spec();
        assert_eq!(cols(d, "walk", 7, 6), [0, 1, 2, 1, 0, 1]);
        assert_eq!(cols(d, "typing", 7, 3), [3, 4, 3]);
        assert_eq!(
            pose_frame(Some(d), "sit", 0, 7),
            PoseCell {
                col: 1,
                synth_sit: true
            }
        );
        assert_eq!(cols(d, "drink", 7, 3), [1, 1, 1]);
        assert_eq!(
            pose_frame(Some(d), "idle", 0, 7),
            PoseCell {
                col: 1,
                synth_sit: false
            }
        );
        assert_eq!(
            pose_frame(Some(d), "reading", 0, 5),
            PoseCell {
                col: 1,
                synth_sit: false
            }
        );
        let p = pet_sprite_spec();
        assert_eq!(cols(p, "walk", 8, 5), [0, 1, 2, 1, 0]);
        assert_eq!(cols(p, "feed", 8, 2), [5, 5]);
        assert_eq!(cols(p, "talk", 8, 3), [6, 7, 6]);
        assert_eq!(
            pose_frame(Some(p), "talk", 0, 6),
            PoseCell {
                col: 5,
                synth_sit: false
            }
        );
        assert_eq!(pose_playback_length(Some(d), "walk", 7), 4);
        assert_eq!(pose_playback_length(Some(d), "typing", 7), 2);
        assert_eq!(pose_playback_length(Some(d), "sit", 7), 1);
        assert_eq!(pose_playback_length(Some(d), "drink", 7), 1);
        assert_eq!(pose_playback_length(Some(p), "walk", 8), 4);
        assert_eq!(pose_playback_length(Some(p), "sit", 8), 2);
        assert_eq!(stand_column(d), 1);
        assert_eq!(stand_column(p), 1);
    }

    #[test]
    fn chains() {
        assert_eq!(pose_chain("drink"), ["drink", "coffee", "idle"]);
        assert_eq!(pose_chain("feed"), ["feed", "drink", "coffee", "idle"]);
        assert_eq!(pose_chain("idle"), ["idle"]);
        assert_eq!(pose_chain("walk"), ["walk", "idle"]);
        assert_eq!(pose_chain(""), ["idle"]);
    }

    #[test]
    fn rows_and_sit_shift() {
        assert_eq!(
            [0, 1, 2, 3, 4, -1, 7].map(sheet_row_for_dir),
            [0, 3, 2, 1, 0, 0, 0]
        );
        assert_eq!(cell_source_row(1, 3), (2, true));
        assert_eq!(cell_source_row(1, 4), (3, false));
        assert_eq!(cell_source_row(3, 1), (0, false));
        assert_eq!(synth_sit_dy(32), 9);
        assert_eq!(synth_sit_dy(16), 4);
        assert_eq!(synth_sit_dy(4), 2);
        assert_eq!(sheet_columns(112, 16), 7);
        assert_eq!(sheet_columns(8, 16), 1);
    }

    #[test]
    fn extreme_frames_wrap() {
        let d = default_character_spec();
        let c = pose_frame(Some(d), "walk", -3, 7).col;
        assert_eq!(c, 1);
        let _ = pose_frame(Some(d), "walk", i64::from(i32::MIN), 7);
        let _ = pose_frame(Some(d), "walk", 9_007_199_254_740_991, 7);
    }
}
