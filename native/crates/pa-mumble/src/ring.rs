//! The receive side's bookkeeping, ported from `MumbleVoice.ts` so it can be proven against it:
//! the jitter ring (`PaVoicePlayout`), a packet's duration from its TOC byte (`opusDurationUs`),
//! the talking indicator and the loss counter of `onAudio`.
//!
//! In the running client the audio itself plays through pa-audio's mixer, whose per-source ring
//! applies the same policy inside the playback callback (see `OPEN.md`, DEV-MUMBLE-1). [`JitterRing`]
//! is the reference that policy is measured against: it keeps the original's evaluation per 128
//! frame render quantum and its trim-at-push, and the fixtures recorded from the TypeScript run
//! through it sample for sample.

/// A user counts as talking until this long after their last voice packet (`TALK_HOLD_MS`).
pub const TALK_HOLD_MS: f64 = 300.0;
/// Jitter buffer depth (`JITTER_S` 0.08 s at 48 kHz).
pub const JITTER_TARGET: usize = 3_840;
/// Hard ceiling on the depth (`JITTER_MAX_S` 0.25 s).
pub const JITTER_MAX: usize = 12_000;
/// Ring capacity (`JITTER_CAP_S` 0.5 s).
pub const JITTER_CAP: usize = 24_000;
/// Web Audio's fixed render quantum, which the original evaluates the ring in.
pub const RENDER_QUANTUM: usize = 128;
/// Our own frame, the fallback duration of anything malformed (`FRAME_US`).
pub const FRAME_US: u32 = 20_000;

/// The receive jitter buffer of one remote user (`PaVoicePlayout`).
///
/// Silent until the ring first reaches `target`, and again after any underrun until it refills;
/// when a push would take it above `max` the oldest audio is dropped back to `target`. It never
/// stretches or resamples: bounded latency beats complete audio.
#[derive(Debug, Clone)]
pub struct JitterRing {
    ring: Vec<f32>,
    target: usize,
    max: usize,
    read: usize,
    write: usize,
    depth: usize,
    primed: bool,
    /// Times the ring ran dry and re-primed.
    pub underruns: u64,
    /// Samples discarded by the ceiling.
    pub dropped: u64,
}

impl JitterRing {
    /// A ring of `capacity` samples.
    pub fn new(capacity: usize, target: usize, max: usize) -> Self {
        Self {
            ring: vec![0.0; capacity],
            target,
            max,
            read: 0,
            write: 0,
            depth: 0,
            primed: false,
            underruns: 0,
            dropped: 0,
        }
    }

    /// The original's ring at 48 kHz: 24 000 / 3 840 / 12 000.
    pub fn mumble() -> Self {
        Self::new(JITTER_CAP, JITTER_TARGET, JITTER_MAX)
    }

    /// Samples queued.
    pub fn depth(&self) -> usize {
        self.depth
    }

    /// Whether audio is being released.
    pub fn primed(&self) -> bool {
        self.primed
    }

    fn drop_oldest(&mut self, n: usize) {
        let n = n.min(self.depth);
        if n == 0 {
            return;
        }
        self.read = (self.read + n) % self.ring.len();
        self.depth -= n;
        self.dropped += n as u64;
    }

    /// Queues decoded samples. Empty or larger than the whole ring: ignored.
    pub fn push(&mut self, samples: &[f32]) {
        let cap = self.ring.len();
        let n = samples.len();
        if n == 0 || n > cap {
            return;
        }
        // Trim back to the target first, so the write below can never outrun the ring.
        if self.depth + n > self.max {
            self.drop_oldest(self.depth + n - self.target);
        }
        for s in samples {
            self.ring[self.write] = *s;
            self.write = if self.write + 1 == cap {
                0
            } else {
                self.write + 1
            };
        }
        self.depth += n;
    }

    /// Takes everything queued, oldest first, leaving the ring empty and its counters and priming
    /// alone. This is what pa-audio's mixer source does with the samples it has when a block
    /// needs more (it plays them and re-primes), which is the one place its policy differs from
    /// [`JitterRing::process`] (DEV-MUMBLE-1); the replay in `tests/ring_mixer.rs` uses it to
    /// model that difference and nothing else.
    pub fn drain_all(&mut self) -> Vec<f32> {
        let cap = self.ring.len();
        let out: Vec<f32> = (0..self.depth)
            .map(|i| self.ring[(self.read + i) % cap])
            .collect();
        self.read = self.write;
        self.depth = 0;
        out
    }

    /// Fills one output block (`process`): silence while not primed, silence and a re-prime when
    /// fewer than `out.len()` samples are queued (the leftover stays), else the oldest samples.
    pub fn process(&mut self, out: &mut [f32]) {
        let n = out.len();
        if !self.primed {
            if self.depth >= self.target {
                self.primed = true;
            } else {
                out.fill(0.0);
                return;
            }
        }
        if self.depth < n {
            self.underruns += 1;
            // Re-prime rather than dribbling out one quantum per arriving packet.
            self.primed = false;
            out.fill(0.0);
            return;
        }
        let cap = self.ring.len();
        for o in out.iter_mut() {
            *o = self.ring[self.read];
            self.read = if self.read + 1 == cap {
                0
            } else {
                self.read + 1
            };
        }
        self.depth -= n;
    }
}

/// Frame duration in microseconds for each of the 32 Opus TOC configurations (`OPUS_CONFIG_US`).
const OPUS_CONFIG_US: [u32; 32] = [
    10_000, 20_000, 40_000, 60_000, 10_000, 20_000, 40_000, 60_000, 10_000, 20_000, 40_000, 60_000,
    10_000, 20_000, 10_000, 20_000, 2_500, 5_000, 10_000, 20_000, 2_500, 5_000, 10_000, 20_000,
    2_500, 5_000, 10_000, 20_000, 2_500, 5_000, 10_000, 20_000,
];

/// Duration of an Opus packet in microseconds, read from its TOC byte (RFC 6716 section 3.1).
/// Mumble does not tell us the frame size and it varies by client, so the packet is the only
/// honest source. A malformed packet counts as our own 20 ms (the decoder will refuse it anyway).
/// No ceiling is applied: a code-3 packet of 63 frames of 20 ms is 1.26 s, as in the original.
pub fn opus_duration_us(packet: &[u8]) -> u32 {
    let Some(&toc) = packet.first() else {
        return FRAME_US;
    };
    let per_frame = OPUS_CONFIG_US[usize::from(toc >> 3)];
    match toc & 3 {
        0 => per_frame,
        1 | 2 => per_frame * 2,
        _ => {
            let Some(&b) = packet.get(1) else {
                return FRAME_US;
            };
            let count = u32::from(b & 0x3f);
            if count > 0 {
                per_frame * count
            } else {
                FRAME_US
            }
        }
    }
}

/// What the receive path remembers about one speaker between packets: the talking indicator and
/// the loss counter of `onAudio`. Times are milliseconds on any monotonic clock (the original's
/// `performance.now()`); injecting them is what lets a fake clock drive it.
#[derive(Debug, Clone)]
pub struct PeerTrack {
    talking_until: f64,
    last_seq: i64,
    /// Packets lost inside talk spurts, in 10 ms units (diagnostic only).
    pub lost: f64,
}

impl Default for PeerTrack {
    fn default() -> Self {
        Self::new()
    }
}

impl PeerTrack {
    /// A speaker never heard from.
    pub fn new() -> Self {
        Self {
            talking_until: 0.0,
            last_seq: -1,
            lost: 0.0,
        }
    }

    /// One incoming packet. A non-empty packet lights the talking indicator for
    /// [`TALK_HOLD_MS`] and is checked for a sequence gap (numbers count 10 ms units, so they jump
    /// by the frame size, and reset on each spurt: only a gap INSIDE a spurt is loss). A
    /// terminator ends the talking state and the numbering, whether it carries audio (official
    /// Mumble) or not (our own).
    pub fn on_packet(&mut self, now_ms: f64, sequence: u32, opus: &[u8], terminator: bool) {
        if !opus.is_empty() {
            self.talking_until = now_ms + TALK_HOLD_MS;
            let expected = self.last_seq as f64 + f64::from(opus_duration_us(opus)) / 10_000.0;
            if self.last_seq >= 0 && f64::from(sequence) > expected {
                self.lost += f64::from(sequence) - expected;
            }
            self.last_seq = i64::from(sequence);
        }
        if terminator {
            self.talking_until = 0.0;
            self.last_seq = -1;
        }
    }

    /// Whether the speaker counts as talking at `now_ms`.
    pub fn is_talking(&self, now_ms: f64) -> bool {
        self.talking_until > now_ms
    }

    /// When the indicator goes out if nothing else arrives (`None` when it is not lit).
    pub fn talking_until(&self) -> Option<f64> {
        (self.talking_until > 0.0).then_some(self.talking_until)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mumble_33_a_burst_is_trimmed_back_to_the_target() {
        let mut r = JitterRing::mumble();
        for _ in 0..12 {
            r.push(&[0.5; 960]);
        }
        assert_eq!(r.depth(), 11_520);
        r.push(&[0.5; 960]); // 12 480 > 12 000: back to 3 840, then the packet
        assert_eq!(r.depth(), 3_840);
        assert_eq!(r.dropped, 12_480 - 3_840);
    }

    #[test]
    fn mumble_33_silent_until_primed_and_again_after_an_underrun() {
        let mut r = JitterRing::mumble();
        let mut out = [1.0f32; RENDER_QUANTUM];
        r.push(&[0.25; 3_000]);
        r.process(&mut out);
        assert!(out.iter().all(|s| *s == 0.0), "below the target: silence");
        r.push(&[0.25; 900]);
        r.process(&mut out);
        assert!(out.iter().all(|s| *s == 0.25));
        // drain to below one quantum: underrun, silence, re-prime
        while r.depth() >= RENDER_QUANTUM {
            r.process(&mut out);
        }
        r.process(&mut out);
        assert_eq!(r.underruns, 1);
        assert!(!r.primed());
        assert!(
            r.depth() > 0 && r.depth() < RENDER_QUANTUM,
            "the leftover stays"
        );
    }

    #[test]
    fn mumble_34_duration_from_the_toc() {
        assert_eq!(opus_duration_us(&[]), 20_000);
        assert_eq!(opus_duration_us(&[0x78]), 20_000); // CELT FB 20 ms, one frame
        assert_eq!(opus_duration_us(&[0x79]), 40_000);
        assert_eq!(
            opus_duration_us(&[0x7b]),
            20_000,
            "code 3 without a count byte"
        );
        assert_eq!(opus_duration_us(&[0x7b, 0x00]), 20_000, "zero frames");
        assert_eq!(opus_duration_us(&[0x7b, 0x3f]), 20_000 * 63);
        assert_eq!(opus_duration_us(&[0x80]), 2_500);
    }

    #[test]
    fn mumble_37_talking_holds_300_ms_and_a_terminator_ends_it() {
        let mut p = PeerTrack::new();
        p.on_packet(1_000.0, 0, &[0x78, 1, 2], false);
        assert!(p.is_talking(1_299.0));
        assert!(!p.is_talking(1_300.0));
        p.on_packet(1_020.0, 2, &[0x78, 1, 2], false);
        assert!(p.is_talking(1_319.0));
        p.on_packet(1_040.0, 4, &[], true);
        assert!(!p.is_talking(1_041.0));
        assert_eq!(p.talking_until(), None);
    }

    #[test]
    fn mumble_34_a_gap_inside_a_spurt_is_loss_and_a_terminator_resets() {
        let mut p = PeerTrack::new();
        p.on_packet(0.0, 0, &[0x78], false);
        p.on_packet(20.0, 2, &[0x78], false);
        assert_eq!(p.lost, 0.0);
        p.on_packet(60.0, 6, &[0x78], false); // expected 4: two units lost
        assert_eq!(p.lost, 2.0);
        p.on_packet(80.0, 8, &[], true);
        p.on_packet(90.0, 0, &[0x78], false);
        assert_eq!(p.lost, 2.0, "numbering restarts after the terminator");
    }
}
