//! Frame cadences and the animation clock (SHAREDLOGIC-28). TS: `office/poseCadence.ts`.
//!
//! A track says how many frames a pose has; the cadence says how fast. One table per pawn kind,
//! because a pet walks at 120 ms and a human at 75. **0 means the world holds that pose still**
//! (a character's idle is the neutral standing frame). A renderer must use [`pose_frame_ms`] and
//! nothing else; [`preview_frame_ms`] is for editors only.

use crate::consts::{
    COFFEE_FRAME_DURATION_SEC, PET_DRINK_FRAME_DURATION_SEC, PET_IDLE_FRAME_DURATION_SEC,
    PET_TAIL_WAG_DURATION_SEC, PET_TALK_FRAME_DURATION_SEC, PET_WALK_FRAME_DURATION_SEC,
    SCUFFLE_FRAME_DURATION_SEC, TYPE_FRAME_DURATION_SEC, WALK_FRAME_DURATION_SEC,
};
use crate::enums::{CharacterPose, PetState};
use crate::{js, posesel};

/// `PREVIEW_FALLBACK_FRAME_MS`: the editor's cadence for a pose the world holds still.
pub const PREVIEW_FALLBACK_FRAME_MS: u32 = 250;
/// `PREVIEW_SLOWDOWN`: the editor slows a moving walk by this factor.
pub const PREVIEW_SLOWDOWN: u32 = 2;

/// Which table a pose name is read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PawnKind {
    /// A 16x32 character (`CHARACTER_POSE_FRAME_MS`).
    Character,
    /// A 16x16 pet (`PET_POSE_FRAME_MS`).
    Pet,
}

/// What is being animated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Animated {
    /// A character pose.
    Character(CharacterPose),
    /// A pet, by synced state. The state resolves through [`posesel::pet_pose`] to the pose whose
    /// frames are drawn (win shows the talk frames, lose the sit frames); a scuffle is the comic
    /// cloud and runs at the cloud's cadence.
    Pet(PetState),
}

fn sec_to_ms(sec: f64) -> u32 {
    js::math_round(sec * 1000.0) as u32
}

/// `poseFrameMs(pose, kind)` for a pose NAME: `table[pose] ?? 0`. An unknown pose, `win`, `lose`,
/// `despawn`, `spawn` and `wander` as a pose key are all 0.
pub fn pose_frame_ms_str(pose: &str, kind: PawnKind) -> u32 {
    match kind {
        PawnKind::Character => match pose {
            "walk" => sec_to_ms(WALK_FRAME_DURATION_SEC),
            "typing" | "reading" => sec_to_ms(TYPE_FRAME_DURATION_SEC),
            "coffee" | "drink" => sec_to_ms(COFFEE_FRAME_DURATION_SEC),
            "sit" => sec_to_ms(TYPE_FRAME_DURATION_SEC),
            _ => 0,
        },
        PawnKind::Pet => match pose {
            "walk" => sec_to_ms(PET_WALK_FRAME_DURATION_SEC),
            "idle" => sec_to_ms(PET_IDLE_FRAME_DURATION_SEC),
            "sit" => sec_to_ms(PET_TAIL_WAG_DURATION_SEC),
            "drink" | "feed" => sec_to_ms(PET_DRINK_FRAME_DURATION_SEC),
            "talk" => sec_to_ms(PET_TALK_FRAME_DURATION_SEC),
            "scuffle" => sec_to_ms(SCUFFLE_FRAME_DURATION_SEC),
            _ => 0,
        },
    }
}

/// `poseFrameMs`: ms per frame in the WORLD; 0 means the pose is held still.
pub fn pose_frame_ms(what: Animated) -> u32 {
    match what {
        Animated::Character(p) => pose_frame_ms_str(p.as_str(), PawnKind::Character),
        Animated::Pet(PetState::Scuffle) => pose_frame_ms_str("scuffle", PawnKind::Pet),
        Animated::Pet(s) => pose_frame_ms_str(posesel::pet_pose(s.as_str()), PawnKind::Pet),
    }
}

/// `previewFrameMs(pose, kind)`: the editor's cadence. A pose the world holds still previews at
/// 250 ms so authored frames can be seen cycling; a MOVING walk is slowed by 2 because the editor
/// shows a still, magnified sprite. Both are factors or fallbacks ON the world's number.
pub fn preview_frame_ms_str(pose: &str, kind: PawnKind) -> u32 {
    let world = pose_frame_ms_str(pose, kind);
    if world == 0 {
        PREVIEW_FALLBACK_FRAME_MS
    } else if pose == "walk" {
        world * PREVIEW_SLOWDOWN
    } else {
        world
    }
}

/// [`preview_frame_ms_str`] for an [`Animated`].
pub fn preview_frame_ms(what: Animated) -> u32 {
    match what {
        Animated::Character(p) => preview_frame_ms_str(p.as_str(), PawnKind::Character),
        Animated::Pet(s) => preview_frame_ms_str(posesel::pet_pose(s.as_str()), PawnKind::Pet),
    }
}

/// The scuffle cloud's frame, derived from the scene clock:
/// `floor(now / (poseFrameMs("scuffle","pet") || 100)) % frames`.
pub fn scuffle_cloud_frame(scene_now_ms: f64, frames: u32) -> u32 {
    let ms = pose_frame_ms_str("scuffle", PawnKind::Pet);
    let step = if ms == 0 { 100.0 } else { f64::from(ms) };
    let n = (scene_now_ms / step).floor();
    n.rem_euclid(f64::from(frames.max(1))) as u32
}

/// The per-character animation clock (`OfficeScene.ts:2672-2698`), run on every non-idle frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AnimClock {
    /// Last pose seen (`animPose`).
    pub pose: Option<String>,
    /// Current frame counter.
    pub frame: u32,
    /// Milliseconds accumulated towards the next frame.
    pub timer_ms: f64,
}

impl AnimClock {
    /// Advances by `delta_ms` for a character in `pose` whose playback length is `len` (from
    /// [`crate::pose::pose_playback_length`]). A pose change resets the counter and advances
    /// nothing that frame. There is no clamp on the delta: a long stall advances many frames.
    pub fn advance(&mut self, pose: &str, delta_ms: f64, len: u32) {
        if self.pose.as_deref() != Some(pose) {
            self.pose = Some(pose.to_owned());
            self.frame = 0;
            self.timer_ms = 0.0;
            return;
        }
        let dur = f64::from(pose_frame_ms_str(pose, PawnKind::Character));
        if dur <= 0.0 {
            return;
        }
        self.timer_ms += delta_ms;
        if self.timer_ms >= dur {
            let len = len.max(1);
            // The while loop of the TS. Repeated subtraction keeps its exact rounding; only a
            // stall of thousands of frames (a suspended laptop) falls back to the closed form.
            let mut steps: u64 = 0;
            while self.timer_ms >= dur && steps < 4096 {
                self.timer_ms -= dur;
                steps += 1;
            }
            if self.timer_ms >= dur {
                let more = (self.timer_ms / dur).floor();
                self.timer_ms = (self.timer_ms - more * dur).max(0.0);
                steps += more as u64;
            }
            self.frame = ((u64::from(self.frame) + steps) % u64::from(len)) as u32;
        }
    }
}

/// Interpolation factor of a character or pet: `1 - exp(-18 * min(delta/1000, 0.1))`.
pub fn interpolation_k(delta_ms: f64) -> f64 {
    1.0 - (-18.0 * (delta_ms / 1000.0).min(0.1)).exp()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_cadences() {
        use CharacterPose::*;
        let c = |p| pose_frame_ms(Animated::Character(p));
        assert_eq!(
            [
                c(Walk),
                c(Typing),
                c(Reading),
                c(Coffee),
                c(Drink),
                c(Sit),
                c(Idle)
            ],
            [75, 300, 300, 500, 500, 300, 0]
        );
        let p = |s: &str, k| pose_frame_ms_str(s, k);
        assert_eq!(p("walk", PawnKind::Pet), 120);
        assert_eq!(p("idle", PawnKind::Pet), 400);
        assert_eq!(p("sit", PawnKind::Pet), 350);
        assert_eq!(p("scuffle", PawnKind::Pet), 90);
        assert_eq!(p("win", PawnKind::Pet), 0);
        assert_eq!(preview_frame_ms(Animated::Character(Walk)), 150);
        assert_eq!(preview_frame_ms(Animated::Character(Idle)), 250);
        assert_eq!(preview_frame_ms(Animated::Character(Typing)), 300);
    }

    #[test]
    fn pet_states_use_their_drawn_pose() {
        assert_eq!(pose_frame_ms(Animated::Pet(PetState::Wander)), 120);
        assert_eq!(pose_frame_ms(Animated::Pet(PetState::Win)), 400);
        assert_eq!(pose_frame_ms(Animated::Pet(PetState::Scuffle)), 90);
        assert_eq!(pose_frame_ms(Animated::Pet(PetState::Despawn)), 400);
    }

    #[test]
    fn scuffle_cloud_cycles_over_four_frames() {
        assert_eq!(scuffle_cloud_frame(0.0, 4), 0);
        assert_eq!(scuffle_cloud_frame(95.0, 4), 1);
        assert_eq!(scuffle_cloud_frame(90.0 * 4.0, 4), 0);
    }

    #[test]
    fn clock_resets_on_pose_change_then_advances() {
        let mut c = AnimClock::default();
        c.advance("walk", 16.0, 4);
        assert_eq!((c.frame, c.timer_ms), (0, 0.0));
        c.advance("walk", 80.0, 4);
        assert_eq!(c.frame, 1);
        // A long stall advances many frames at once: 75 * 6 + 10 ms is six steps.
        c.advance("walk", 460.0, 4);
        assert_eq!(c.frame, (1 + 6) % 4);
        c.advance("idle", 1000.0, 1);
        assert_eq!(c.frame, 0);
        c.advance("idle", 1000.0, 1);
        assert_eq!(c.frame, 0);
    }

    #[test]
    fn interpolation_is_capped() {
        assert!(interpolation_k(10_000.0) <= 1.0 - (-1.8_f64).exp() + 1e-12);
        assert_eq!(interpolation_k(0.0), 0.0);
    }
}
