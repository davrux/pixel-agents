//! Hand-built frames against the real handshake: what the decoder does with bytes the server
//! never sends (unknown refIds, a field index the type lacks, truncation, ops only a filtered
//! array uses, a TYPE_ID it does not know). The refIds are those of a fresh `RoomState`
//! (wire.md 3.9.3): characters 1, pets 2, karts 3, race 4, furnitureOn 5, slicks 6, tvScreens 7.
#![allow(missing_docs)]

mod common;

use common::*;
use pa_wire::{Collection, SchemaDecoder, StateEvent};

fn fresh() -> SchemaDecoder {
    let h = load_json(&fixtures_dir().join("wire-codec/handshake.json"));
    let seq = load_json(&fixtures_dir().join("wire-codec/sequence.json"));
    let mut d = SchemaDecoder::from_handshake(&b64(h["handshakeB64"].as_str().unwrap())).unwrap();
    d.apply_full(&b64(seq["steps"][0]["fullB64"].as_str().unwrap()))
        .unwrap();
    d
}

#[test]
fn wire_49_an_unknown_ref_is_skipped_to_the_next_known_structure() {
    let mut d = fresh();
    // switch to refId 250 (unknown), a few ops that belong to nothing, then the race: phase = 2.
    let patch = [
        0xFF, 0xCC, 250, 0x84, 0xA4, b'i', b'd', b'l', b'e', 0xFF, 4, 0x80, 2,
    ];
    let ev = d.apply_patch(&patch).unwrap();
    assert_eq!(d.state().race.phase, 2);
    assert_eq!(ev, [StateEvent::RaceChanged]);
    let reports = d.take_reports();
    assert!(
        reports.iter().any(|r| r.what == "unknown-ref"),
        "{reports:?}"
    );
    assert_eq!(d.dropped_frames(), 0, "salvaged, not dropped");
}

#[test]
fn wire_49_a_field_index_the_type_lacks_is_skipped_too() {
    let mut d = fresh();
    // race index 40 does not exist; skip to the next switch to the race and set phase = 3.
    let patch = [0xFF, 4, 0xA8, 5, 0xFF, 4, 0x80, 3];
    d.apply_patch(&patch).unwrap();
    assert_eq!(d.state().race.phase, 3);
    assert!(
        d.take_reports()
            .iter()
            .any(|r| r.what == "definition-mismatch")
    );
}

#[test]
fn wire_49_a_truncated_patch_is_dropped_whole_and_reported_once() {
    let mut d = fresh();
    let before = d.state().clone();
    // race.phase = 5 (fine), then race.timerMs ADD with no value bytes.
    let patch = [0xFF, 4, 0x80, 5, 0x81];
    let err = d.apply_patch(&patch).unwrap_err();
    assert_eq!(err.what, "patch");
    assert!(err.detail.contains("truncated"), "{}", err.detail);
    assert_eq!(
        d.state(),
        &before,
        "the first op was NOT applied: the patch is atomic"
    );
    assert_eq!(d.dropped_frames(), 1);
    // The same failure again is counted but not reported again.
    assert_eq!(d.apply_patch(&patch).unwrap(), []);
    assert_eq!(d.dropped_frames(), 2);
    // And the decoder is still good.
    d.apply_patch(&[0xFF, 4, 0x80, 7]).unwrap();
    assert_eq!(d.state().race.phase, 7);
}

#[test]
fn wire_06_every_cut_of_a_patch_is_an_error_that_changes_nothing_or_a_shorter_valid_patch() {
    // [switch to characters][ADD key "9" -> refId 30][switch to 30][id=9 (int32)][state="abc"]
    let full = [
        0xFF, 1, 0x80, 0, 0xA1, b'9', 30, 0xFF, 30, 0x80, 9, 0, 0, 0, 0x84, 0xA3, b'a', b'b', b'c',
    ];
    for cut in 0..full.len() {
        let mut d = fresh();
        let before = d.state().clone();
        let patch = &full[..full.len() - cut];
        match d.apply_patch(patch) {
            Err(_) => assert_eq!(
                d.state(),
                &before,
                "cut {cut}: an error leaves the state alone"
            ),
            Ok(_) if d.dropped_frames() > 0 => {
                assert_eq!(d.state(), &before, "cut {cut}: a silent drop too")
            }
            Ok(_) => {
                // The cut fell between operations: what is there is a valid, shorter patch.
                assert!(
                    [2, 7, 9, 14, full.len()].contains(&patch.len()),
                    "cut {cut} len {} was accepted",
                    patch.len()
                );
            }
        }
    }
    let mut d = fresh();
    d.apply_patch(&full).unwrap();
    assert_eq!(d.state().characters["9"].id, 9);
    assert_eq!(d.state().characters["9"].state, "abc");
}

#[test]
fn array_ops_only_a_filtered_array_uses_decode_like_the_js_decoder() {
    let mut d = fresh();
    // furnitureOn is refId 5. ADD_BY_REFID for an unknown ref lands at the end (index = length).
    d.apply_patch(&[0xFF, 5, 0x81, 0xCC, 77, 0xA1, b'x'])
        .unwrap();
    assert_eq!(d.state().furniture_on, ["x"]);
    // MOVE (0x20) writes the value at the index.
    d.apply_patch(&[0xFF, 5, 0x20, 0, 0xA1, b'y']).unwrap();
    assert_eq!(d.state().furniture_on, ["y"]);
    // DELETE_BY_REFID for a ref that is not known: nothing happens.
    d.apply_patch(&[0xFF, 5, 0x21, 0xCC, 99]).unwrap();
    assert_eq!(d.state().furniture_on, ["y"]);
    // REVERSE and CLEAR.
    d.apply_patch(&[0xFF, 5, 0x80, 1, 0xA1, b'z', 0x0F])
        .unwrap();
    assert_eq!(d.state().furniture_on, ["z", "y"]);
    d.apply_patch(&[0xFF, 5, 0x0A]).unwrap();
    assert!(d.state().furniture_on.is_empty());
    // A gap-write leaves holes that are compacted away at the end of the structure.
    d.apply_patch(&[0xFF, 5, 0x80, 3, 0xA1, b'q', 0x80, 0, 0xA1, b'p'])
        .unwrap();
    assert_eq!(d.state().furniture_on, ["p", "q"]);
    // An absurd index is refused (the dry pass fails; nothing changes).
    let before = d.state().clone();
    assert!(
        d.apply_patch(&[0xFF, 5, 0x80, 0xCE, 0xFF, 0xFF, 0xFF, 0x7F, 0xA1, b'!'])
            .is_err()
    );
    assert_eq!(d.state(), &before);
}

#[test]
fn type_id_with_an_unknown_type_falls_back_to_the_declared_one() {
    let mut d = fresh();
    // characters (refId 1): ADD index 0, key "7", child refId 30, TYPE_ID 213 with type id 9999;
    // then the child's id field = 7 (int32).
    let patch = [
        0xFF, 1, 0x80, 0, 0xA1, b'7', 30, 213, 0xCD, 0x0F, 0x27, 0xFF, 30, 0x80, 7, 0, 0, 0,
    ];
    let ev = d.apply_patch(&patch).unwrap();
    assert_eq!(d.state().characters["7"].id, 7);
    assert_eq!(
        ev,
        [
            StateEvent::Added(Collection::Characters, "7".into()),
            StateEvent::Changed(Collection::Characters, "7".into(), vec!["id"]),
        ]
    );
}

#[test]
fn from_handshake_refuses_garbage_without_panicking() {
    assert!(SchemaDecoder::from_handshake(&[]).is_err());
    assert!(SchemaDecoder::from_handshake(&[1, 2, 3]).is_err());
    let h = load_json(&fixtures_dir().join("wire-codec/handshake.json"));
    let hs = b64(h["handshakeB64"].as_str().unwrap());
    for n in [1, 10, 100, 1000, hs.len() - 1] {
        let _ = SchemaDecoder::from_handshake(&hs[..n]);
    }
}

#[test]
fn nothing_accumulates_over_many_joins_and_leaves() {
    // wire.md 3.9.3 reference counting: entries added and removed over and over leave no
    // structures behind (steps 82 and 83 of the scripted sequence add 30 characters, then
    // remove them again).
    let seq = load_json(&fixtures_dir().join("wire-codec/sequence.json"));
    let steps = seq["steps"].as_array().unwrap();
    let h = load_json(&fixtures_dir().join("wire-codec/handshake.json"));
    let mut d = SchemaDecoder::from_handshake(&b64(h["handshakeB64"].as_str().unwrap())).unwrap();
    d.apply_full(&b64(steps[0]["fullB64"].as_str().unwrap()))
        .unwrap();
    for s in &steps[..82] {
        d.apply_patch(&b64(s["patchB64"].as_str().unwrap()))
            .unwrap();
    }
    let add = b64(steps[82]["patchB64"].as_str().unwrap());
    let del = b64(steps[83]["patchB64"].as_str().unwrap());
    let baseline = d.live_refs();
    for round in 0..2000 {
        d.apply_patch(&add).unwrap();
        assert!(d.state().characters.len() >= 30, "round {round}");
        assert!(d.live_refs() > baseline);
        d.apply_patch(&del).unwrap();
        assert_eq!(
            d.live_refs(),
            baseline,
            "round {round}: structures were left behind"
        );
    }
    assert_eq!(d.dropped_frames(), 0);
    // (step 66 of the sequence carries dir = 255: the one report this run may have)
    assert!(d.take_reports().iter().all(|r| r.what == "state-mismatch"));
}
