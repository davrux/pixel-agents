//! `shared/src/office/poseCadence.ts`: how FAST each pose plays, one table per body kind. A track
//! says how many frames; this says how long each lasts. 0 = a pose the world holds still.

use crate::constants::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoseKind {
    Character,
    Pet,
}

/// `CHARACTER_POSE_FRAME_MS`.
pub const CHARACTER_POSE_FRAME_MS: [(&str, f64); 6] = [
    ("walk", WALK_FRAME_DURATION_SEC * 1000.0),
    ("typing", TYPE_FRAME_DURATION_SEC * 1000.0),
    ("reading", TYPE_FRAME_DURATION_SEC * 1000.0),
    ("coffee", COFFEE_FRAME_DURATION_SEC * 1000.0),
    ("drink", COFFEE_FRAME_DURATION_SEC * 1000.0),
    ("sit", TYPE_FRAME_DURATION_SEC * 1000.0),
];

/// `PET_POSE_FRAME_MS`.
pub const PET_POSE_FRAME_MS: [(&str, f64); 7] = [
    ("walk", PET_WALK_FRAME_DURATION_SEC * 1000.0),
    ("idle", PET_IDLE_FRAME_DURATION_SEC * 1000.0),
    ("sit", PET_TAIL_WAG_DURATION_SEC * 1000.0),
    ("drink", PET_DRINK_FRAME_DURATION_SEC * 1000.0),
    ("feed", PET_DRINK_FRAME_DURATION_SEC * 1000.0),
    ("talk", PET_TALK_FRAME_DURATION_SEC * 1000.0),
    ("scuffle", SCUFFLE_FRAME_DURATION_SEC * 1000.0),
];

pub const PREVIEW_FALLBACK_FRAME_MS: f64 = 250.0;
/// A walk cycle that reads fine crossing tiles reads frantic standing still in an editor.
pub const PREVIEW_SLOWDOWN: f64 = 2.0;

/// `poseFrameMs`: the world's cadence; 0 for a pose held still. A renderer uses this and nothing else.
pub fn pose_frame_ms(pose: &str, kind: PoseKind) -> f64 {
    let table: &[(&str, f64)] = match kind {
        PoseKind::Pet => &PET_POSE_FRAME_MS,
        PoseKind::Character => &CHARACTER_POSE_FRAME_MS,
    };
    table.iter().find(|(p, _)| *p == pose).map(|(_, ms)| *ms).unwrap_or(0.0)
}

/// `previewFrameMs`: editors only — a fallback for static poses and the slowdown for moving ones.
pub fn preview_frame_ms(pose: &str, kind: PoseKind) -> f64 {
    let world = pose_frame_ms(pose, kind);
    if world == 0.0 {
        return PREVIEW_FALLBACK_FRAME_MS;
    }
    if pose == "walk" {
        world * PREVIEW_SLOWDOWN
    } else {
        world
    }
}
