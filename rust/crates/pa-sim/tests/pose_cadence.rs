//! poseCadence.int.test.ts: one cadence table per body kind, derived from the engine constants.

use pa_sim::constants::*;
use pa_sim::pose_cadence::*;

use PoseKind::{Character as C, Pet as P};

/// Every cadence is the engine constant, not a number somebody typed.
#[test]
fn every_cadence_is_the_engine_constant_not_a_number_somebody_typed() {
    assert_eq!(pose_frame_ms("walk", C), WALK_FRAME_DURATION_SEC * 1000.0);
    assert_eq!(pose_frame_ms("typing", C), TYPE_FRAME_DURATION_SEC * 1000.0);
    assert_eq!(pose_frame_ms("reading", C), TYPE_FRAME_DURATION_SEC * 1000.0);
    assert_eq!(pose_frame_ms("coffee", C), COFFEE_FRAME_DURATION_SEC * 1000.0);
    assert_eq!(pose_frame_ms("walk", P), PET_WALK_FRAME_DURATION_SEC * 1000.0);
    assert_eq!(pose_frame_ms("idle", P), PET_IDLE_FRAME_DURATION_SEC * 1000.0);
    assert_eq!(pose_frame_ms("sit", P), PET_TAIL_WAG_DURATION_SEC * 1000.0);
    assert_eq!(pose_frame_ms("drink", P), PET_DRINK_FRAME_DURATION_SEC * 1000.0);
    assert_eq!(pose_frame_ms("talk", P), PET_TALK_FRAME_DURATION_SEC * 1000.0);
    assert_eq!(pose_frame_ms("walk", C), 75.0, "a character walk frame is 75 ms");
    assert_eq!(pose_frame_ms("walk", P), 120.0, "a pet walks at its own cadence");
}

/// A preview slows a MOVING pose and leaves every other one alone.
#[test]
fn a_preview_slows_a_moving_pose_and_leaves_every_other_one_alone() {
    assert_eq!(preview_frame_ms("walk", C), pose_frame_ms("walk", C) * PREVIEW_SLOWDOWN);
    assert_eq!(preview_frame_ms("walk", C), 150.0);
    assert_eq!(preview_frame_ms("walk", P), 240.0);
    for (kind, poses) in [(C, &["typing", "reading", "coffee"][..]), (P, &["sit", "talk"][..])] {
        for pose in poses {
            assert_eq!(
                preview_frame_ms(pose, kind),
                pose_frame_ms(pose, kind),
                "{pose} is stationary in the world too"
            );
        }
    }
}

/// Every pose the pet engine animates has a cadence in the table (read off pets.rs's call sites).
#[test]
fn every_pose_the_pet_engine_animates_has_a_cadence_in_the_table() {
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/engine/pets.rs")).unwrap();
    let mut used: Vec<String> = Vec::new();
    for (at, _) in src.match_indices("advance_pet_frame(pet,") {
        let call = &src[at..at + src[at..].find(';').unwrap()];
        let mut rest = call;
        while let Some(i) = rest.find("PET_") {
            let tail = &rest[i..];
            let end = tail
                .find(|c: char| !(c.is_ascii_uppercase() || c == '_'))
                .unwrap_or(tail.len());
            used.push(tail[..end].to_owned());
            rest = &tail[end..];
        }
    }
    assert!(used.len() >= 5, "expected several animated pet poses, found {used:?}");
    let consts = [
        ("PET_IDLE_FRAME_DURATION_SEC", PET_IDLE_FRAME_DURATION_SEC),
        ("PET_WALK_FRAME_DURATION_SEC", PET_WALK_FRAME_DURATION_SEC),
        ("PET_TAIL_WAG_DURATION_SEC", PET_TAIL_WAG_DURATION_SEC),
        ("PET_DRINK_FRAME_DURATION_SEC", PET_DRINK_FRAME_DURATION_SEC),
        ("PET_TALK_FRAME_DURATION_SEC", PET_TALK_FRAME_DURATION_SEC),
    ];
    for name in used {
        let secs = consts
            .iter()
            .find(|(n, _)| *n == name)
            .unwrap_or_else(|| panic!("unknown cadence {name}"))
            .1;
        assert!(
            PET_POSE_FRAME_MS.iter().any(|(_, ms)| *ms == secs * 1000.0),
            "{name} has no table entry"
        );
    }
}

/// A pose the world holds still reports zero, and only a preview substitutes for it.
#[test]
fn a_pose_the_world_holds_still_reports_zero_and_only_a_preview_substitutes_for_it() {
    assert_eq!(pose_frame_ms("idle", C), 0.0);
    assert_eq!(pose_frame_ms("sleep", P), 0.0);
    assert_eq!(pose_frame_ms("nonsense", C), 0.0);
    assert!(!CHARACTER_POSE_FRAME_MS.iter().any(|(p, _)| *p == "idle"));
    assert_eq!(preview_frame_ms("idle", C), PREVIEW_FALLBACK_FRAME_MS);
    assert_eq!(preview_frame_ms("sleep", P), PREVIEW_FALLBACK_FRAME_MS);
}
