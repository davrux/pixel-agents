//! The in-process stand-in for the cargo-fuzz targets (`crates/pa-wire/fuzz`): mutated recordings
//! and random bytes go through every entry point; nothing may panic, and a frame the decoder
//! drops must leave it exactly as it was. `PA_WIRE_FUZZ_ITERS` sets the count (default 20 000
//! per target; the 2026-11-27 run used 3 000 000 in release mode, see native/docs).
#![allow(missing_docs, clippy::print_stderr)]

mod common;

use common::*;
use pa_wire::{Frame, SchemaDecoder, ServerMsg};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// A state as text: `RoomState == RoomState` is false when a NaN the server sent is in it.
fn same(s: &pa_wire::RoomState) -> String {
    format!("{s:?}")
}

fn iters() -> usize {
    std::env::var("PA_WIRE_FUZZ_ITERS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(20_000)
}

const INTERESTING: [u8; 12] = [
    0x00, 0x01, 0x0A, 0x0F, 0x21, 0x40, 0x7F, 0x80, 0x81, 0xC0, 0xD5, 0xFF,
];

fn mutate(rng: &mut Rng, base: &[u8]) -> Vec<u8> {
    let mut b = base.to_vec();
    for _ in 0..=rng.below(4) {
        match rng.below(8) {
            0 if !b.is_empty() => {
                let i = rng.below(b.len());
                b[i] ^= 1 << rng.below(8);
            }
            1 if !b.is_empty() => {
                let i = rng.below(b.len());
                b[i] = rng.next() as u8;
            }
            2 if !b.is_empty() => {
                let i = rng.below(b.len());
                b[i] = INTERESTING[rng.below(INTERESTING.len())];
            }
            3 => {
                let n = rng.below(b.len() + 1);
                b.truncate(n);
            }
            4 => {
                let i = rng.below(b.len() + 1);
                b.insert(i, INTERESTING[rng.below(INTERESTING.len())]);
            }
            5 if b.len() > 1 => {
                let (i, j) = (rng.below(b.len()), rng.below(b.len()));
                let (lo, hi) = (i.min(j), i.max(j));
                let chunk = b[lo..hi].to_vec();
                let at = rng.below(b.len() + 1);
                for (k, c) in chunk.into_iter().enumerate() {
                    b.insert((at + k).min(b.len()), c);
                }
            }
            6 if !b.is_empty() => {
                let i = rng.below(b.len());
                b.remove(i);
            }
            _ => {
                let n = rng.below(24);
                let tail: Vec<u8> = (0..n).map(|_| rng.next() as u8).collect();
                b.extend(tail);
            }
        }
    }
    b
}

fn garbage(rng: &mut Rng) -> Vec<u8> {
    (0..rng.below(64))
        .map(|_| {
            if rng.below(3) == 0 {
                INTERESTING[rng.below(INTERESTING.len())]
            } else {
                rng.next() as u8
            }
        })
        .collect()
}

/// A decoder at some step with the patch and the full state that follow it.
type Case = (SchemaDecoder, Vec<u8>, Vec<u8>);

fn corpus() -> (Vec<u8>, Vec<Case>) {
    // (decoder after step i, patch i+1, full state i+1) over the real sequence and the ops.
    let mut out = Vec::new();
    let h = load_json(&fixtures_dir().join("wire-codec/handshake.json"));
    let handshake = b64(h["handshakeB64"].as_str().unwrap());
    let seq = load_json(&fixtures_dir().join("wire-codec/sequence.json"));
    let steps = seq["steps"].as_array().unwrap();
    let mut d = SchemaDecoder::from_handshake(&handshake).unwrap();
    d.apply_full(&b64(steps[0]["fullB64"].as_str().unwrap()))
        .unwrap();
    for s in steps {
        let patch = b64(s["patchB64"].as_str().unwrap());
        let full = b64(s["fullB64"].as_str().unwrap());
        out.push((d.clone(), patch.clone(), full));
        d.apply_patch(&patch).unwrap();
    }
    let ops = load_json(&local_fixtures().join("ops.json"));
    let hs2 = b64(ops["handshakeB64"].as_str().unwrap());
    let mut d = SchemaDecoder::from_handshake(&hs2).unwrap();
    d.apply_full(&b64(ops["firstFullB64"].as_str().unwrap()))
        .unwrap();
    for s in ops["steps"].as_array().unwrap() {
        let patch = b64(s["patchB64"].as_str().unwrap());
        out.push((
            d.clone(),
            patch.clone(),
            b64(s["fullB64"].as_str().unwrap()),
        ));
        d.apply_patch(&patch).unwrap();
    }
    (handshake, out)
}

#[test]
fn mutated_patches_and_states_never_panic_and_a_dropped_frame_changes_nothing() {
    let (_, corpus) = corpus();
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let (mut dropped, mut applied) = (0usize, 0usize);
    for n in 0..iters() {
        let (base, patch, full) = &corpus[rng.below(corpus.len())];
        let as_full = rng.below(4) == 0;
        let input = if rng.below(10) == 0 {
            garbage(&mut rng)
        } else {
            mutate(&mut rng, if as_full { full } else { patch })
        };
        let mut d = base.clone();
        let (before_state, before_dropped) = (same(d.state()), d.dropped_frames());
        let result = if as_full {
            d.apply_full(&input)
        } else {
            d.apply_patch(&input)
        };
        let was_dropped = d.dropped_frames() > before_dropped;
        if was_dropped {
            dropped += 1;
            assert_eq!(
                same(d.state()),
                before_state,
                "iteration {n}: a dropped frame changed the state (input {input:02x?})"
            );
            if let Err(r) = &result {
                assert!(!r.what.is_empty() && !r.detail.is_empty());
            }
            // And it still decodes what comes next, to the same state as an untouched copy.
            let mut clean = base.clone();
            let a = clean.apply_patch(patch);
            let b = d.apply_patch(patch);
            assert_eq!(a.is_ok(), b.is_ok());
            if !as_full {
                assert_eq!(
                    same(d.state()),
                    same(clean.state()),
                    "iteration {n}: the decoder was damaged by a dropped frame"
                );
            }
        } else {
            applied += 1;
            let _ = d.state().to_json();
            let _ = d.take_reports();
        }
    }
    eprintln!("decoder: {dropped} frames dropped, {applied} applied");
    assert!(
        dropped > 0,
        "the mutations must actually hit the error paths"
    );
}

#[test]
fn a_mutated_handshake_never_panics() {
    let (hs, _) = corpus();
    let mut rng = Rng(42);
    let mut ok = 0;
    for _ in 0..iters() / 4 {
        let input = if rng.below(8) == 0 {
            garbage(&mut rng)
        } else {
            mutate(&mut rng, &hs)
        };
        if let Ok(mut d) = SchemaDecoder::from_handshake(&input) {
            ok += 1;
            // a decoder built from a damaged handshake must still take frames without panicking
            let _ = d.apply_full(&garbage(&mut rng));
            let _ = d.apply_patch(&garbage(&mut rng));
            let _ = d.type_table_json();
        }
    }
    eprintln!("{ok} damaged handshakes still built a decoder");
}

#[test]
fn frames_and_messages_never_panic() {
    let text =
        std::fs::read_to_string(fixtures_dir().join("wire/join-uponu/frames.jsonl")).unwrap();
    let frames: Vec<Vec<u8>> = text
        .lines()
        .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
        .filter(|f| f["dir"] == "s2c")
        .map(|f| b64(f["b64"].as_str().unwrap()))
        .filter(|b| b.len() < 5_000)
        .collect();
    let mut rng = Rng(7);
    let (mut parsed, mut decoded) = (0, 0);
    for _ in 0..iters() {
        let base = &frames[rng.below(frames.len())];
        let input = if rng.below(10) == 0 {
            garbage(&mut rng)
        } else {
            mutate(&mut rng, base)
        };
        if let Ok(f) = Frame::parse(&input) {
            parsed += 1;
            if let Frame::RoomData { ty, payload } = f {
                if ServerMsg::decode(&ty, payload.as_ref()).is_ok() {
                    decoded += 1;
                }
                if let Some(p) = payload {
                    let _ = pa_wire::to_json(&p);
                    let again = pa_wire::pack(&p);
                    let _ = pa_wire::unpack(&again);
                }
            }
        }
        let _ = pa_wire::unpack(&input);
    }
    eprintln!("{parsed} frames parsed, {decoded} messages decoded");
    assert!(parsed > 0 && decoded > 0);
}

/// Found by cargo-fuzz (schema_patch, 2026-11-27): a NaN in the state made a harness that compared
/// `RoomState`s with `==` report a dropped frame as a change. The decoder was right; the NaN is
/// what the JS decoder would also hold (`NaN !== NaN`, so such a field is "changed" every time).
#[test]
fn fuzz_regression_a_nan_in_the_state_is_not_a_change_by_a_dropped_frame() {
    let input =
        std::fs::read(local_fixtures().join("fuzz-regressions/schema-patch-nan.bin")).unwrap();
    let h = load_json(&fixtures_dir().join("wire-codec/handshake.json"));
    let seq = load_json(&fixtures_dir().join("wire-codec/sequence.json"));
    let mut d = SchemaDecoder::from_handshake(&b64(h["handshakeB64"].as_str().unwrap())).unwrap();
    d.apply_full(&b64(seq["steps"][0]["fullB64"].as_str().unwrap()))
        .unwrap();
    let mut rest = input.as_slice();
    let mut saw_nan = false;
    while let Some((&head, tail)) = rest.split_first() {
        let n = usize::from(head >> 1).min(tail.len());
        let (frame, next) = tail.split_at(n);
        let (before, dropped) = (same(d.state()), d.dropped_frames());
        let _ = if head & 1 == 1 {
            d.apply_full(frame)
        } else {
            d.apply_patch(frame)
        };
        if d.dropped_frames() > dropped {
            assert_eq!(same(d.state()), before);
        }
        saw_nan |= d
            .state()
            .characters
            .values()
            .any(|c| c.bubble_timer.is_nan());
        rest = next;
    }
    assert!(saw_nan, "the input is the one that put a NaN in the state");
}
