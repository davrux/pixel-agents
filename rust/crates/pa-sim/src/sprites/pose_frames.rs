//! `shared/src/office/sprites/poseFrames.ts`: a pose → a sheet COLUMN, by arithmetic. The server
//! needs only the playback length (a pet's frame advance); the column resolver is here so both
//! sides of the port share one implementation of the chain.
//!
//! No allocation: a track's sequence is (start, available count, pingpong), and the TypeScript
//! array `[s, s+1, …, s+n-1, s+n-2, …, s+1]` is indexed arithmetically.

use super::character_spec::{CharacterSpec, TrackPlay, default_character_spec};
use crate::types::Direction;

/// `SHEET_ROWS`.
pub const SHEET_ROWS: [&str; 4] = ["down", "up", "right", "left"];

/// `sheetRowForDir`.
pub fn sheet_row_for_dir(dir: Direction) -> u32 {
    dir.sheet_row()
}

/// `PoseFrame`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PoseFrame {
    pub col: u32,
    /// The stand column drawn lower — `sit` is a transform, not a track.
    pub synth_sit: bool,
}

#[derive(Clone, Copy)]
struct Seq {
    start: u32,
    n: u32,
    pingpong: bool,
}

impl Seq {
    fn len(self) -> u32 {
        if self.pingpong && self.n > 2 {
            self.n + self.n - 2
        } else {
            self.n
        }
    }

    fn at(self, frame: i64) -> u32 {
        let len = self.len() as i64;
        let k = (((frame % len) + len) % len) as u32;
        if k < self.n {
            self.start + k
        } else {
            self.start + (self.n - 2) - (k - self.n)
        }
    }
}

fn slot(spec: &CharacterSpec, name: &str) -> Option<(u32, u32, TrackPlay)> {
    let mut off = 0;
    let mut found = None;
    // A Map built by `set` keeps the LAST track of a duplicated name, at its own offset.
    for t in &spec.tracks {
        if t.name == name {
            found = Some((off, t.frames, t.play));
        }
        off += t.frames;
    }
    found
}

fn sequence(spec: &CharacterSpec, name: &str, available: u32) -> Option<Seq> {
    let (start, count, play) = slot(spec, name)?;
    let n = count.min(available.saturating_sub(start));
    (n > 0).then_some(Seq {
        start,
        n,
        pingpong: play == TrackPlay::Pingpong,
    })
}

/// `standColumn`: the walk track's middle frame, or column 1.
pub fn stand_column(spec: &CharacterSpec) -> u32 {
    match slot(spec, "walk") {
        Some((start, count, _)) => start + 1.min(count.saturating_sub(1)),
        None => 1,
    }
}

/// `POSE_FALLBACK`: a pose borrows ART (never cadence) from another.
pub const POSE_FALLBACK: [(&str, &str); 2] = [("drink", "coffee"), ("feed", "drink")];

fn fallback_of(name: &str) -> Option<&'static str> {
    POSE_FALLBACK.iter().find(|(p, _)| *p == name).map(|(_, f)| *f)
}

/// `poseChain`: the pose, what it borrows from (linked, visited-set guarded), then idle.
pub fn pose_chain(pose: &str) -> Vec<String> {
    let mut chain: Vec<String> = Vec::new();
    let mut name: Option<&str> = Some(pose);
    while let Some(n) = name {
        if chain.iter().any(|c| c == n) {
            break;
        }
        chain.push(n.to_owned());
        name = fallback_of(n);
    }
    if !chain.iter().any(|c| c == "idle") {
        chain.push("idle".to_owned());
    }
    chain
}

/// Walk the chain after `pose` without allocating; first borrowed sequence wins.
fn borrowed(spec: &CharacterSpec, pose: &str, available: u32) -> Option<Seq> {
    let mut seen: [&str; 8] = [""; 8];
    let mut seen_n = 0;
    let mut name = Some(pose);
    let mut first = true;
    let mut idle_seen = false;
    while let Some(n) = name {
        if seen[..seen_n].contains(&n) || seen_n == seen.len() {
            break;
        }
        seen[seen_n] = n;
        seen_n += 1;
        idle_seen |= n == "idle";
        if !first && let Some(s) = sequence(spec, n, available) {
            return Some(s);
        }
        first = false;
        name = fallback_of(n);
    }
    if !idle_seen {
        sequence(spec, "idle", available)
    } else {
        None
    }
}

/// `poseFrame`.
pub fn pose_frame(spec: Option<&CharacterSpec>, pose: &str, frame: i64, available: u32) -> PoseFrame {
    let def;
    let s = match spec {
        Some(s) => s,
        None => {
            def = default_character_spec();
            &def
        }
    };
    let stand = stand_column(s);
    if let Some(own) = sequence(s, pose, available) {
        return PoseFrame {
            col: own.at(frame),
            synth_sit: false,
        };
    }
    let still = stand.min(available.saturating_sub(1));
    if pose == "sit" {
        return PoseFrame {
            col: still,
            synth_sit: true,
        };
    }
    if let Some(b) = borrowed(s, pose, available) {
        return PoseFrame {
            col: b.at(frame),
            synth_sit: false,
        };
    }
    PoseFrame {
        col: still,
        synth_sit: false,
    }
}

/// `posePlaybackLength`: what a frame counter cycles through — walking the SAME chain the column
/// resolver walks, or the two drift out of step.
pub fn pose_playback_length(spec: Option<&CharacterSpec>, pose: &str, available: u32) -> u32 {
    let def;
    let s = match spec {
        Some(s) => s,
        None => {
            def = default_character_spec();
            &def
        }
    };
    if let Some(own) = sequence(s, pose, available) {
        return own.len();
    }
    if pose == "sit" {
        return 1;
    }
    borrowed(s, pose, available).map(Seq::len).unwrap_or(1)
}
