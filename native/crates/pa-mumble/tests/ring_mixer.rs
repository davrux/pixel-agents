//! MUMBLE-33: the jitter policy that actually plays audio.
//!
//! `JitterRing` is proven against the TypeScript worklet sample for sample (`fixtures.rs`), but
//! the running client does not use it: `Playback` pushes into a pa-audio mixer source, whose ring
//! applies the same policy inside the playback callback (DEV-MUMBLE-1). So the recorded traces
//! (`ring.json`, 4 800 operations over twelve configurations) are replayed here through that
//! source itself, pulled by hand at the block sizes the fixture names, and compared with the
//! reference ring operation by operation.
//!
//! What may differ is stated, and nothing else is allowed to:
//!
//! 1. Quantisation. The worklet is evaluated per 128-frame quantum and trims when a packet is
//!    pushed; the mixer trims at the start of a pull. So the pushes between two pulls are applied
//!    as one (`pending`), in both subjects.
//! 2. An underrun. The worklet outputs a silent block and keeps what it had; the mixer plays what
//!    it had, pads with silence and starts again empty. The reference is told the same
//!    (`drain_all`) and the expected block is "leftover, then zeros". The underrun COUNT is the
//!    worklet's.
//! 3. A push the two cannot treat alike: bigger than the reference's capacity, or one that
//!    overruns the mixer's ring, or a burst bigger than the prebuffer into a ring over the
//!    ceiling (the worklet keeps the burst whole, the mixer trims it to the prebuffer). Those are
//!    not compared; the mixer is held to its own contract (bounded by the ceiling after the
//!    pull) and both subjects restart empty.

use pa_audio::{OfflineMixer, SourceConfig, SourceHandle, SourceId};
use pa_mumble::ring::JitterRing;
mod common;
use common::fixture;

struct Subject {
    om: OfflineMixer,
    src: SourceHandle,
    reference: JitterRing,
    pending: Vec<f32>,
}

impl Subject {
    fn new(cap: usize, target: usize, max: usize) -> Self {
        let mut om = OfflineMixer::new();
        let src = om.mixer().add_source_with(
            SourceId("mumble:1".into()),
            SourceConfig {
                capacity: cap,
                prebuffer: target,
                ceiling: max,
            },
        );
        // The source is added through a command the callback picks up at its first block.
        om.mix(&mut [0.0]);
        Subject {
            om,
            src,
            reference: JitterRing::new(cap, target, max),
            pending: Vec::new(),
        }
    }
}

#[test]
fn mumble_33_the_mixer_source_plays_the_recorded_traces_like_the_worklet() {
    let f = fixture("ring.json");
    let (mut compared, mut skipped, mut restarts, mut underruns) = (0usize, 0usize, 0usize, 0u64);
    for script in f["scripts"].as_array().unwrap() {
        let c = &script["config"];
        let (cap, target, max) = (
            c["capacity"].as_u64().unwrap() as usize,
            c["target"].as_u64().unwrap() as usize,
            c["max"].as_u64().unwrap() as usize,
        );
        // The mixer never builds a ring smaller than this.
        let mixer_cap = cap.max(256);
        let mut sub = Subject::new(cap, target, max);
        // Set when a pending push left the domain where the policies coincide.
        let mut left_domain = false;
        let (mut base_underruns, mut base_trimmed) = (0u64, 0u64);

        for (i, op) in script["ops"].as_array().unwrap().iter().enumerate() {
            let n = op["n"].as_u64().unwrap() as usize;
            if op["op"] == "push" {
                let start = op["start"].as_f64().unwrap() as f32;
                sub.pending.extend((0..n).map(|k| start + k as f32));
                continue;
            }

            // A pull: first apply what arrived since the last one.
            let pending = std::mem::take(&mut sub.pending);
            if !pending.is_empty() {
                let depth = sub.reference.depth();
                let in_domain = pending.len() <= cap
                    && (depth + pending.len() <= max || pending.len() <= target)
                    && depth + pending.len() <= mixer_cap;
                if in_domain {
                    sub.reference.push(&pending);
                } else {
                    left_domain = true;
                }
                sub.src.push(&pending);
            }

            let mut got = vec![-1f32; n];
            sub.om.mix(&mut got);

            if left_domain {
                // Not compared with the worklet; the mixer's own contract holds, then start over.
                assert!(
                    sub.src.buffered() <= max,
                    "script {} op {i}: depth {} over the ceiling after a pull",
                    script["mix"],
                    sub.src.buffered()
                );
                skipped += 1;
                restarts += 1;
                sub = Subject::new(cap, target, max);
                left_domain = false;
                (base_underruns, base_trimmed) = (0, 0);
                continue;
            }

            // The reference, with the one stated difference applied.
            let before = sub.reference.clone();
            let before_underruns = sub.reference.underruns;
            let mut want = vec![-1f32; n];
            sub.reference.process(&mut want);
            if sub.reference.underruns > before_underruns {
                // The ceiling does not apply at pull in the reference (it trimmed at push), so the
                // leftover is exactly what was queued.
                let mut leftover = before.clone().drain_all();
                leftover.resize(n, 0.0);
                want = leftover;
                sub.reference.drain_all();
                underruns += 1;
            }

            assert_eq!(got, want, "script {} op {i}: samples", script["mix"]);
            assert_eq!(
                sub.src.buffered(),
                sub.reference.depth(),
                "script {} op {i}: depth",
                script["mix"]
            );
            assert_eq!(
                sub.src.underruns() - base_underruns,
                sub.reference.underruns,
                "script {} op {i}: underruns",
                script["mix"]
            );
            assert_eq!(
                sub.src.trimmed() - base_trimmed,
                sub.reference.dropped,
                "script {} op {i}: samples dropped by the ceiling",
                script["mix"]
            );
            compared += 1;
        }
    }
    // The comparison must be about most of the trace, not the few operations that happen to agree.
    assert!(compared > 1_500, "only {compared} pulls compared");
    assert!(
        compared > 3 * skipped,
        "compared {compared}, left the shared domain {skipped} times ({restarts} restarts)"
    );
    assert!(
        underruns >= 20,
        "the underrun path must be exercised ({underruns})"
    );
}

/// The real configuration, one packet at a time as `Playback::on_audio` pushes them and a 480-sample
/// callback pulling in between: a steady 20 ms stream plays, a stall re-primes, and a burst is
/// trimmed to the prebuffer. The shapes the fixtures cannot name.
#[test]
fn mumble_33_the_real_policy_on_a_stream_a_stall_and_a_burst() {
    let mut om = OfflineMixer::new();
    let mut src = om.mixer().add_source_with(
        SourceId("mumble:2".into()),
        SourceConfig {
            capacity: 24_000,
            prebuffer: 3_840,
            ceiling: 12_000,
        },
    );
    om.mix(&mut [0.0]);
    let mut out = vec![0f32; 480];
    // 20 ms packets, a 10 ms callback: silent until 80 ms are queued.
    let mut next = 1.0f32;
    let mut heard_at = None;
    for step in 0..40 {
        if step % 2 == 0 {
            let p: Vec<f32> = (0..960).map(|k| next + k as f32).collect();
            next += 960.0;
            src.push(&p);
        }
        om.mix(&mut out);
        if heard_at.is_none() && out.iter().any(|v| *v != 0.0) {
            heard_at = Some(step);
        }
    }
    // 4 packets (3 840 samples) are queued after the 7th step; audio starts on the pull after.
    let heard_at = heard_at.expect("a steady stream is heard");
    assert!(
        (6..=8).contains(&heard_at),
        "prebuffer of 80 ms: heard at step {heard_at}"
    );
    assert_eq!(src.underruns(), 0);
    // A stall: nothing arrives, the ring drains and re-primes (one underrun, then silence).
    for _ in 0..30 {
        om.mix(&mut out);
    }
    assert_eq!(src.underruns(), 1);
    assert!(!src.playing());
    // A burst of 400 ms (a TCP stall released at once) is cut back to the 80 ms prebuffer.
    for _ in 0..20 {
        let p: Vec<f32> = (0..960).map(|k| next + k as f32).collect();
        next += 960.0;
        src.push(&p);
    }
    let queued = src.buffered();
    om.mix(&mut out);
    assert_eq!(src.trimmed() as usize, queued - 3_840);
    assert_eq!(src.buffered(), 3_840 - 480);
    // What survives is the NEWEST audio.
    assert!(
        out[0] > next - 3_840.0 - 1.0,
        "the oldest samples were dropped"
    );
}
