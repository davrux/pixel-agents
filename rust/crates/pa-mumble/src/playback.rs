//! The receive path (MUMBLE-32, MUMBLE-33, MUMBLE-34, MUMBLE-37): one Opus decoder and one mixer
//! source per remote speaker, created on that speaker's first packet and kept across talk spurts.
//!
//! The ring each source owns (80 ms to prime, 250 ms ceiling, 500 ms capacity) lives in pa-audio's
//! mixer and runs inside the playback callback. This module owns what is per speaker: the decoder,
//! the gain, and the talking and loss bookkeeping ([`PeerTrack`]).
//!
//! Ported from `native/crates/pa-mumble/src/playback.rs`.

use crate::protocol::IncomingAudio;
use crate::ring::{JITTER_CAP, JITTER_MAX, JITTER_TARGET, PeerTrack};
use pa_audio::mixer::MAX_VOICES;
use pa_audio::opus::{Decoder, MAX_FRAME_SAMPLES};
use pa_audio::{Mixer, SourceConfig, SourceHandle, SourceId};
use std::collections::{BTreeMap, BTreeSet};

struct Peer {
    decoder: Decoder,
    source: SourceHandle,
    track: PeerTrack,
    /// Decoded samples handed to the mixer, for the optional per-peer statistics.
    pushed: u64,
}

/// What the stats line of one speaker says (`pa-mb-audiodebug`).
#[derive(Debug, Clone, PartialEq)]
pub struct PeerStats {
    /// Queued samples.
    pub depth: usize,
    /// Times the ring ran dry.
    pub underruns: u64,
    /// Samples the ceiling discarded.
    pub dropped: u64,
    /// Packets lost inside spurts, in 10 ms units.
    pub lost: f64,
    /// Samples decoded so far.
    pub pushed: u64,
}

/// Most speakers held at once: the mixer's own voice limit, so a speaker beyond it could not be
/// heard anyway, and a server cannot make a client hold a decoder per session id it invents.
pub const MAX_PEERS: usize = MAX_VOICES;

/// All speakers.
pub struct Playback {
    mixer: Mixer,
    peers: BTreeMap<u32, Peer>,
    scratch: Vec<f32>,
}

impl Playback {
    /// Playback into `mixer`'s Mumble group.
    pub fn new(mixer: Mixer) -> Self {
        Self {
            mixer,
            peers: BTreeMap::new(),
            scratch: vec![0.0; MAX_FRAME_SAMPLES],
        }
    }

    fn ensure_peer(&mut self, session: u32) -> Option<&mut Peer> {
        if !self.peers.contains_key(&session) {
            if self.peers.len() >= MAX_PEERS {
                return None;
            }
            let decoder = Decoder::new().ok()?;
            let source = self.mixer.add_source_with(
                SourceId(format!("mumble:{session}")),
                SourceConfig {
                    capacity: JITTER_CAP,
                    prebuffer: JITTER_TARGET,
                    ceiling: JITTER_MAX,
                },
            );
            self.peers.insert(
                session,
                Peer {
                    decoder,
                    source,
                    track: PeerTrack::new(),
                    pushed: 0,
                },
            );
        }
        self.peers.get_mut(&session)
    }

    /// One incoming packet at `now_ms`. The peer is created on its first packet (an empty
    /// terminator creates it too). `gain` is the speaker's volume as the caller resolved it (0 for a
    /// locally muted name). Local mute, volume 0 and deafen act on gain only: the audio is still
    /// decoded and the talking dot still lights.
    ///
    /// A packet the decoder refuses is skipped: a libopus decoder survives a bad packet, where the
    /// original's WebCodecs decoder had to be rebuilt (and cost the rest of the talk spurt).
    pub fn on_audio(&mut self, now_ms: f64, a: &IncomingAudio, gain: f32) {
        let mut scratch = std::mem::take(&mut self.scratch);
        if let Some(peer) = self.ensure_peer(a.session) {
            peer.source.set_gain(gain);
            peer.track.on_packet(now_ms, a.sequence, &a.opus, a.terminator);
            if !a.opus.is_empty()
                && let Ok(n) = peer.decoder.decode(Some(&a.opus), &mut scratch)
                && n > 0
            {
                peer.source.push(&scratch[..n]);
                peer.pushed += n as u64;
            }
        }
        self.scratch = scratch;
    }

    /// A speaker's volume changed.
    pub fn set_gain(&mut self, session: u32, gain: f32) {
        if let Some(p) = self.peers.get(&session) {
            p.source.set_gain(gain);
        }
    }

    /// Forgets a speaker (their `UserRemove`).
    pub fn drop_peer(&mut self, session: u32) {
        if let Some(p) = self.peers.remove(&session) {
            // The mixer plays out what is queued after a handle is dropped; a speaker who left
            // should not be heard finishing a sentence after the roster says they are gone.
            p.source.set_gain(0.0);
        }
    }

    /// Everyone who is talking at `now_ms`.
    pub fn talking(&self, now_ms: f64) -> BTreeSet<u32> {
        self.peers
            .iter()
            .filter(|(_, p)| p.track.is_talking(now_ms))
            .map(|(s, _)| *s)
            .collect()
    }

    /// The moment the next indicator goes out, if any is lit.
    pub fn next_expiry(&self, now_ms: f64) -> Option<f64> {
        self.peers
            .values()
            .filter(|p| p.track.is_talking(now_ms))
            .filter_map(|p| p.track.talking_until())
            .fold(None, |m: Option<f64>, t| Some(m.map_or(t, |m| m.min(t))))
    }

    /// Per-speaker statistics.
    pub fn stats(&self) -> Vec<(u32, PeerStats)> {
        self.peers
            .iter()
            .map(|(s, p)| {
                (
                    *s,
                    PeerStats {
                        depth: p.source.buffered(),
                        underruns: p.source.underruns(),
                        dropped: p.source.trimmed(),
                        lost: p.track.lost,
                        pushed: p.pushed,
                    },
                )
            })
            .collect()
    }

    /// Number of speakers held.
    pub fn len(&self) -> usize {
        self.peers.len()
    }

    /// Whether no speaker is held.
    pub fn is_empty(&self) -> bool {
        self.peers.is_empty()
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        // Torn down means silent, not "finishes what it had queued".
        for p in self.peers.values() {
            p.source.set_gain(0.0);
        }
    }
}
