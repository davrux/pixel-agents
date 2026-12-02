//! The mixer: Mumble speakers, call participants, chimes and race sound into one mono 48 kHz
//! stream, which the playback callback fans out to the device channels and also hands to the
//! capture chain as the far end (the APM's reverse stream).
//!
//! **Real-time contract.** `MixerCore::mix` runs inside the playback callback and never locks,
//! allocates or frees. Everything it owns was allocated before it got there; things it must drop
//! (a finished one-shot holding an `Arc`, a removed source) go to a graveyard ring and are freed
//! by the control thread. Control-side handles talk to it through `rtrb` rings and atomics.

use crate::synth::race::RaceSound;
use crate::{AudioError, SAMPLE_RATE};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Most voices the callback will mix at once (sources + one-shots). More are refused.
pub const MAX_VOICES: usize = 64;
/// Default capacity of a source's sample ring: 500 ms (Mumble's `JITTER_CAP_S`).
pub const DEFAULT_SOURCE_CAPACITY: usize = SAMPLE_RATE as usize / 2;
/// Frames the callback mixes at a time (a bigger callback is processed in pieces).
const BLOCK: usize = 1024;

/// Pushes as many of `src` as fit into a ring; returns how many were taken.
#[allow(unsafe_code)]
pub(crate) fn push_slice(prod: &mut Producer<f32>, src: &[f32]) -> usize {
    let n = src.len().min(prod.slots());
    if n == 0 {
        return 0;
    }
    match prod.write_chunk_uninit(n) {
        Ok(mut chunk) => {
            let (a, b) = chunk.as_mut_slices();
            let split = a.len();
            for (dst, s) in a.iter_mut().zip(&src[..split]) {
                dst.write(*s);
            }
            for (dst, s) in b.iter_mut().zip(&src[split..n]) {
                dst.write(*s);
            }
            // SAFETY: `a` and `b` together hold exactly `n` slots and every one was written above.
            unsafe { chunk.commit_all() };
            n
        }
        Err(_) => 0,
    }
}

fn f32_bits(v: f32) -> AtomicU32 {
    AtomicU32::new(v.to_bits())
}
fn load_f32(a: &AtomicU32) -> f32 {
    f32::from_bits(a.load(Ordering::Relaxed))
}

/// Which graph a speech source belongs to. Master volume and deafen are per group, because in the
/// TS they are separate graphs: Mumble has `pa-mb-master` and deafen, the conference its own master
/// (`pa-zv-master`, 0..2) and no deafen of Mumble's, and the app's own sounds (chimes, the race
/// voice) belong to neither and are scaled only by the alert volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SourceGroup {
    /// Mumble speakers.
    #[default]
    Mumble,
    /// LiveKit call participants.
    Conference,
}

impl SourceGroup {
    /// Number of groups.
    const COUNT: usize = 2;
    fn index(self) -> usize {
        match self {
            SourceGroup::Mumble => 0,
            SourceGroup::Conference => 1,
        }
    }
}

/// `clampVol`: 0..=2, a non-finite value is 1.
fn clamp_master(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 2.0)
    } else {
        1.0
    }
}

/// Mixer source id (caller-chosen, e.g. a Mumble session or a LiveKit identity).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SourceId(pub String);

/// How a source's ring is played out. `prebuffer` and `ceiling` are Mumble's jitter buffer
/// (MUMBLE-33): silent until `prebuffer` samples are queued, and again after any underrun until
/// it has refilled; if more than `ceiling` samples are queued the oldest are discarded back down
/// to `prebuffer`. Zero for either disables it (a LiveKit participant is played as it arrives).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceConfig {
    /// Ring capacity in samples.
    pub capacity: usize,
    /// Depth that must be queued before audio is released, in samples.
    pub prebuffer: usize,
    /// Depth above which the backlog is trimmed to `prebuffer`, in samples.
    pub ceiling: usize,
}

impl Default for SourceConfig {
    fn default() -> Self {
        Self {
            capacity: DEFAULT_SOURCE_CAPACITY,
            prebuffer: 0,
            ceiling: 0,
        }
    }
}

/// State a source shares between its handle and the callback.
struct SourceShared {
    gain: AtomicU32,
    /// The handle was dropped: play out what is queued, then go.
    closed: AtomicBool,
    /// The group whose master volume and deafen apply to this source.
    group: usize,
    /// Samples the callback needed and did not have (after the first release).
    underrun_samples: AtomicU64,
    /// Times the playout stalled and had to refill.
    underruns: AtomicU64,
    /// Samples discarded by the ceiling.
    trimmed_samples: AtomicU64,
    /// Whether audio is currently being released (false while prebuffering).
    playing: AtomicBool,
}

struct Stream {
    cons: Consumer<f32>,
    shared: Arc<SourceShared>,
    cfg: SourceConfig,
    /// Released from prebuffering.
    primed: bool,
}

struct OneShot {
    data: Arc<[f32]>,
    pos: usize,
    gain: f32,
}

/// What the race voice's controller asks for; the callback applies it at the next block.
pub(crate) struct RaceControl {
    seq: AtomicU32,
    run: AtomicBool,
    speed: AtomicU32,
    top: AtomicU32,
    sliding: AtomicBool,
    volume: AtomicU32,
    /// When the output was last asked for on this voice's behalf (ms on `wake_clock`).
    last_wake_ms: AtomicU64,
}

/// How often a voice that is wanted but not sounding may ask for the output again.
const RACE_REWAKE_MS: u64 = 500;

fn wake_clock() -> u64 {
    static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    T0.get_or_init(std::time::Instant::now)
        .elapsed()
        .as_millis() as u64
}

impl RaceControl {
    pub(crate) fn new() -> Self {
        Self {
            seq: AtomicU32::new(0),
            run: AtomicBool::new(false),
            speed: f32_bits(0.0),
            top: f32_bits(1.0),
            sliding: AtomicBool::new(false),
            volume: f32_bits(1.0),
            last_wake_ms: AtomicU64::new(0),
        }
    }
    /// Whether this call may ask for the output: always when `force`, else at most every
    /// [`RACE_REWAKE_MS`]. (`last_wake_ms` holds the time plus one; zero is "never".)
    pub(crate) fn may_wake(&self, force: bool) -> bool {
        let now = wake_clock();
        let last = self.last_wake_ms.load(Ordering::Relaxed);
        if force || last == 0 || now.saturating_sub(last - 1) >= RACE_REWAKE_MS {
            self.last_wake_ms.store(now + 1, Ordering::Relaxed);
            return true;
        }
        false
    }
    pub(crate) fn start(&self) {
        self.run.store(true, Ordering::Release);
        self.seq.fetch_add(1, Ordering::Release);
    }
    pub(crate) fn stop(&self) {
        self.run.store(false, Ordering::Release);
        self.seq.fetch_add(1, Ordering::Release);
    }
    pub(crate) fn update(&self, speed: f32, top: f32, sliding: bool, volume: f32) {
        self.speed.store(speed.to_bits(), Ordering::Relaxed);
        self.top.store(top.to_bits(), Ordering::Relaxed);
        self.sliding.store(sliding, Ordering::Relaxed);
        self.volume.store(volume.to_bits(), Ordering::Relaxed);
        self.seq.fetch_add(1, Ordering::Release);
    }
    pub(crate) fn running(&self) -> bool {
        self.run.load(Ordering::Acquire)
    }
}

enum Voice {
    Stream(Stream),
    Once(OneShot),
}

enum Cmd {
    Add(Box<Voice>),
    /// Install the race voice (allocated by the controller).
    Race(Box<RaceSound>, Arc<RaceControl>),
}

/// State visible to everyone, written by the callback and read by the control side.
pub(crate) struct MixerShared {
    /// Per group (`SourceGroup`): master volume and deafen.
    master: [AtomicU32; SourceGroup::COUNT],
    deaf: [AtomicBool; SourceGroup::COUNT],
    /// Live voices (streams + one-shots): the control side adds one per accepted voice, the
    /// callback takes one off when it retires a voice.
    live: AtomicUsize,
    /// Callbacks mixed; the engine's idle check and the tests read it.
    pub(crate) blocks: AtomicU64,
    /// Whether the race voice is sounding.
    race_running: AtomicBool,
}

/// The mixer's control-side handle. Cheap to clone.
#[derive(Clone)]
pub struct Mixer {
    pub(crate) shared: Arc<MixerShared>,
    /// Asks the engine to have an output open (a no-op for a mixer without one).
    wake: Arc<dyn Fn() + Send + Sync>,
    cmd: Arc<Mutex<Producer<Cmd>>>,
    pub(crate) race: Arc<Mutex<Option<Arc<RaceControl>>>>,
}

/// The callback-side half, owned by the playback stream.
pub struct MixerCore {
    shared: Arc<MixerShared>,
    cmd: Consumer<Cmd>,
    grave: Producer<Box<Voice>>,
    slots: Vec<Option<Box<Voice>>>,
    race: Option<(Box<RaceSound>, Arc<RaceControl>, u32)>,
    voice_scratch: Vec<f32>,
    /// The far-end tap for the echo canceller, while a capture is running.
    reverse: Option<(Producer<f32>, Arc<AtomicBool>)>,
}

/// Everything the control thread needs to empty the graveyard.
pub(crate) struct Grave(Consumer<Box<Voice>>);

impl Grave {
    /// Frees whatever the callback retired.
    pub(crate) fn sweep(&mut self) {
        while let Ok(b) = self.0.pop() {
            drop(b);
        }
    }
}

pub(crate) struct ReverseTap {
    /// Consumer end of the far-end ring (48 kHz mono, what the speakers were given).
    pub(crate) cons: Consumer<f32>,
}

/// Creates the control handle, the callback half, the graveyard and the reverse tap.
pub(crate) fn new_mixer(
    wake: Arc<dyn Fn() + Send + Sync>,
) -> (Mixer, MixerCore, Grave, ReverseTap) {
    let (rev_tx, rev_rx) = RingBuffer::new(SAMPLE_RATE as usize / 2);
    let rev_on = Arc::new(AtomicBool::new(false));
    let (cmd_tx, cmd_rx) = RingBuffer::new(MAX_VOICES * 2);
    let (grave_tx, grave_rx) = RingBuffer::new(MAX_VOICES * 4);
    let shared = Arc::new(MixerShared {
        master: [f32_bits(1.0), f32_bits(1.0)],
        deaf: [AtomicBool::new(false), AtomicBool::new(false)],
        live: AtomicUsize::new(0),
        blocks: AtomicU64::new(0),
        race_running: AtomicBool::new(false),
    });
    let mixer = Mixer {
        shared: shared.clone(),
        wake,
        cmd: Arc::new(Mutex::new(cmd_tx)),
        race: Arc::new(Mutex::new(None)),
    };
    let core = MixerCore {
        shared,
        cmd: cmd_rx,
        grave: grave_tx,
        slots: (0..MAX_VOICES).map(|_| None).collect(),
        race: None,
        voice_scratch: vec![0.0; BLOCK],
        reverse: Some((rev_tx, rev_on.clone())),
    };
    (mixer, core, Grave(grave_rx), ReverseTap { cons: rev_rx })
}

/// A mixer with no device behind it, pulled by hand one block at a time. It exists so a test can
/// replay a trace through the very code the playback callback runs (`mix` is that callback's body)
/// at block sizes it chooses, with no thread and no clock in the way. Not part of the API.
#[doc(hidden)]
pub struct OfflineMixer {
    mixer: Mixer,
    core: MixerCore,
    grave: Grave,
}

#[doc(hidden)]
impl OfflineMixer {
    /// A fresh mixer.
    pub fn new() -> Self {
        let (mixer, core, grave, _rev) = new_mixer(Arc::new(|| {}));
        Self { mixer, core, grave }
    }

    /// The control handle (add sources here).
    pub fn mixer(&self) -> Mixer {
        self.mixer.clone()
    }

    /// One callback: mixes `out.len()` samples.
    pub fn mix(&mut self, out: &mut [f32]) {
        self.core.mix(out);
        self.grave.sweep();
    }
}

#[doc(hidden)]
impl Default for OfflineMixer {
    fn default() -> Self {
        Self::new()
    }
}

impl Mixer {
    fn send(&self, cmd: Cmd) -> Result<(), AudioError> {
        let mut tx = self
            .cmd
            .lock()
            .map_err(|_| AudioError::Backend("mixer poisoned".into()))?;
        tx.push(cmd)
            .map_err(|_| AudioError::Backend("mixer command ring is full".into()))
    }

    /// Adds a Mumble speech source with the default ring (`SourceConfig::default()`).
    pub fn add_source(&self, id: SourceId) -> SourceHandle {
        self.add_source_with(id, SourceConfig::default())
    }

    /// Adds a Mumble speech source. If the mixer is full the handle is returned but disconnected:
    /// pushes report 0 samples taken.
    pub fn add_source_with(&self, id: SourceId, cfg: SourceConfig) -> SourceHandle {
        self.add_source_in(SourceGroup::Mumble, id, cfg)
    }

    /// Adds a speech source to a group (see [`SourceGroup`]).
    pub fn add_source_in(
        &self,
        group: SourceGroup,
        id: SourceId,
        cfg: SourceConfig,
    ) -> SourceHandle {
        let (prod, cons) = RingBuffer::new(cfg.capacity.max(256));
        let shared = Arc::new(SourceShared {
            gain: f32_bits(1.0),
            closed: AtomicBool::new(false),
            group: group.index(),
            underrun_samples: AtomicU64::new(0),
            underruns: AtomicU64::new(0),
            trimmed_samples: AtomicU64::new(0),
            playing: AtomicBool::new(false),
        });
        let accepted = self.shared.live.load(Ordering::Relaxed) < MAX_VOICES
            && self
                .send(Cmd::Add(Box::new(Voice::Stream(Stream {
                    cons,
                    shared: shared.clone(),
                    cfg,
                    primed: cfg.prebuffer == 0,
                }))))
                .is_ok();
        if accepted {
            self.shared.live.fetch_add(1, Ordering::Relaxed);
            (self.wake)();
        }
        SourceHandle {
            id,
            prod,
            shared,
            accepted,
        }
    }

    /// Plays a rendered buffer once, at `gain`. It is not a speech source: no group's master volume
    /// or deafen applies to it (the alert volume is already in the buffer). False if the mixer is
    /// full.
    pub fn play(&self, data: Arc<[f32]>, gain: f32) -> bool {
        if self.shared.live.load(Ordering::Relaxed) >= MAX_VOICES {
            return false;
        }
        let ok = self
            .send(Cmd::Add(Box::new(Voice::Once(OneShot {
                data,
                pos: 0,
                gain,
            }))))
            .is_ok();
        if ok {
            self.shared.live.fetch_add(1, Ordering::Relaxed);
            (self.wake)();
        }
        ok
    }

    /// A group's master volume, 0..=2 (`clampVol`; the sliders are 0..200 %), applied to that
    /// group's sources only. A non-finite value is 1.
    pub fn set_group_master(&self, group: SourceGroup, v: f32) {
        self.shared.master[group.index()].store(clamp_master(v).to_bits(), Ordering::Relaxed);
    }

    /// A group's master volume.
    pub fn group_master(&self, group: SourceGroup) -> f32 {
        load_f32(&self.shared.master[group.index()])
    }

    /// Deafen a group: its sources are consumed but not heard (`master gain 0 if deafened`).
    /// Other groups, chimes and the race sound are not affected.
    pub fn set_group_deaf(&self, group: SourceGroup, deaf: bool) {
        self.shared.deaf[group.index()].store(deaf, Ordering::Relaxed);
    }

    /// Whether a group is deafened.
    pub fn group_deaf(&self, group: SourceGroup) -> bool {
        self.shared.deaf[group.index()].load(Ordering::Relaxed)
    }

    /// Mumble's master volume (`pa-mb-master`).
    pub fn set_master(&self, v: f32) {
        self.set_group_master(SourceGroup::Mumble, v);
    }

    /// Mumble's master volume.
    pub fn master(&self) -> f32 {
        self.group_master(SourceGroup::Mumble)
    }

    /// Mumble's deafen: Mumble's speakers are muted, nothing else (not the conference, not the
    /// chimes or the race sound).
    pub fn set_deaf(&self, deaf: bool) {
        self.set_group_deaf(SourceGroup::Mumble, deaf);
    }

    /// Whether Mumble is deafened.
    pub fn deaf(&self) -> bool {
        self.group_deaf(SourceGroup::Mumble)
    }

    /// Voices the mixer is currently holding (sources and one-shots still playing).
    pub fn voices(&self) -> usize {
        self.shared.live.load(Ordering::Relaxed)
    }

    /// Asks the engine to have an output open (what adding a voice does). Idempotent and cheap.
    pub(crate) fn wake(&self) {
        (self.wake)();
    }

    /// Whether the race voice is sounding (as of the last block).
    pub(crate) fn race_sounding(&self) -> bool {
        self.shared.race_running.load(Ordering::Relaxed)
    }

    /// Whether anything is sounding or could sound without being asked again.
    pub fn busy(&self) -> bool {
        self.voices() > 0 || self.shared.race_running.load(Ordering::Relaxed)
    }

    /// Callbacks mixed so far.
    pub fn blocks(&self) -> u64 {
        self.shared.blocks.load(Ordering::Relaxed)
    }

    /// Installs a race voice and returns its controller (once; later calls return the same).
    pub(crate) fn race_control(&self) -> Result<Arc<RaceControl>, AudioError> {
        let mut slot = self
            .race
            .lock()
            .map_err(|_| AudioError::Backend("mixer poisoned".into()))?;
        if let Some(c) = slot.as_ref() {
            return Ok(c.clone());
        }
        let control = Arc::new(RaceControl::new());
        *slot = Some(control.clone());
        // The synth is built off the audio thread and off the caller's (the scene's): its
        // wavetables are about a tenth of a second of arithmetic. Until it arrives, requests
        // wait in the control block and the first block after it applies them.
        let me = self.clone();
        let c = control.clone();
        std::thread::Builder::new()
            .name("pa-audio-race-init".into())
            .spawn(move || {
                let voice = Box::new(RaceSound::new());
                let _ = me.send(Cmd::Race(voice, c));
                (me.wake)();
            })
            .map_err(|e| AudioError::Backend(format!("race voice: {e}")))?;
        Ok(control)
    }
}

/// Producer end of one mixer source; dropping it removes the source (after what is queued has
/// played out).
pub struct SourceHandle {
    id: SourceId,
    prod: Producer<f32>,
    shared: Arc<SourceShared>,
    accepted: bool,
}

impl SourceHandle {
    /// The id this source was added with.
    pub fn id(&self) -> &SourceId {
        &self.id
    }

    /// Pushes 48 kHz mono samples; returns how many fit.
    pub fn push(&mut self, samples: &[f32]) -> usize {
        if !self.accepted {
            return 0;
        }
        push_slice(&mut self.prod, samples)
    }

    /// Per-source gain.
    pub fn set_gain(&self, g: f32) {
        let g = if g.is_finite() {
            g.clamp(0.0, 8.0)
        } else {
            1.0
        };
        self.shared.gain.store(g.to_bits(), Ordering::Relaxed);
    }

    /// Samples queued and not yet played.
    pub fn buffered(&self) -> usize {
        self.prod.buffer().capacity() - self.prod.slots()
    }

    /// Free space in the ring, in samples.
    pub fn free(&self) -> usize {
        self.prod.slots()
    }

    /// Whether audio is being released (false while prebuffering).
    pub fn playing(&self) -> bool {
        self.shared.playing.load(Ordering::Relaxed)
    }

    /// Times the playout ran dry and had to refill.
    pub fn underruns(&self) -> u64 {
        self.shared.underruns.load(Ordering::Relaxed)
    }

    /// Samples the ceiling discarded.
    pub fn trimmed(&self) -> u64 {
        self.shared.trimmed_samples.load(Ordering::Relaxed)
    }
}

impl Drop for SourceHandle {
    fn drop(&mut self) {
        // The callback retires the voice once what is queued has played out.
        self.shared.closed.store(true, Ordering::Release);
    }
}

impl MixerCore {
    /// The flag that switches the far-end tap on (the control thread owns it while capture runs).
    pub(crate) fn reverse_flag(&self) -> Arc<AtomicBool> {
        self.reverse
            .as_ref()
            .map(|(_, f)| f.clone())
            .unwrap_or_default()
    }

    /// Mixes `out.len()` mono samples (replacing the contents).
    ///
    /// Safe to call from the playback callback: no allocation, no locks.
    pub fn mix(&mut self, out: &mut [f32]) {
        let mut offset = 0;
        while offset < out.len() {
            let n = (out.len() - offset).min(BLOCK);
            self.mix_block(&mut out[offset..offset + n]);
            offset += n;
        }
        self.shared.blocks.fetch_add(1, Ordering::Relaxed);
    }

    fn mix_block(&mut self, out: &mut [f32]) {
        let n = out.len();
        // New voices.
        while let Ok(cmd) = self.cmd.pop() {
            match cmd {
                Cmd::Add(v) => {
                    if let Some(slot) = self.slots.iter_mut().find(|s| s.is_none()) {
                        *slot = Some(v);
                    } else {
                        // Full: retire it unplayed.
                        self.shared.live.fetch_sub(1, Ordering::Relaxed);
                        let _ = self.grave.push(v);
                    }
                }
                Cmd::Race(voice, control) => self.race = Some((voice, control, u32::MAX)),
            }
        }
        out.fill(0.0);
        let deaf = [
            self.shared.deaf[0].load(Ordering::Relaxed),
            self.shared.deaf[1].load(Ordering::Relaxed),
        ];
        let master = [
            load_f32(&self.shared.master[0]),
            load_f32(&self.shared.master[1]),
        ];
        for slot in self.slots.iter_mut() {
            let Some(voice) = slot.as_deref_mut() else {
                continue;
            };
            let finished = match voice {
                Voice::Once(o) => {
                    let end = (o.pos + n).min(o.data.len());
                    for (dst, src) in out.iter_mut().zip(&o.data[o.pos..end]) {
                        *dst += *src * o.gain;
                    }
                    o.pos = end;
                    o.pos >= o.data.len()
                }
                Voice::Stream(s) => {
                    let g = s.shared.group.min(SourceGroup::COUNT - 1);
                    let gain = if deaf[g] {
                        0.0
                    } else {
                        load_f32(&s.shared.gain) * master[g]
                    };
                    let scratch = &mut self.voice_scratch[..n];
                    Self::pull(s, scratch);
                    for (dst, src) in out.iter_mut().zip(scratch.iter()) {
                        *dst += *src * gain;
                    }
                    // Gone once closed and drained.
                    s.shared.closed.load(Ordering::Acquire) && s.cons.is_empty()
                }
            };
            if finished && let Some(v) = slot.take() {
                self.shared.live.fetch_sub(1, Ordering::Relaxed);
                // If the graveyard is full the voice is dropped here; that cannot happen with
                // 64 slots and a 256-entry ring that the control thread sweeps.
                let _ = self.grave.push(v);
            }
        }
        if let Some((synth, control, seen)) = self.race.as_mut() {
            let seq = control.seq.load(Ordering::Acquire);
            if seq != *seen {
                *seen = seq;
                if control.run.load(Ordering::Acquire) {
                    synth.start();
                    synth.update(
                        load_f32(&control.speed),
                        load_f32(&control.top),
                        control.sliding.load(Ordering::Relaxed),
                        load_f32(&control.volume),
                    );
                } else {
                    synth.stop();
                }
            }
            synth.render_add(out);
            self.shared
                .race_running
                .store(synth.running(), Ordering::Relaxed);
        }
        if let Some((tx, on)) = self.reverse.as_mut()
            && on.load(Ordering::Relaxed)
        {
            push_slice(tx, out);
        }
    }

    /// Fills `out` from a stream's ring, applying the jitter policy.
    fn pull(s: &mut Stream, out: &mut [f32]) {
        let avail = s.cons.slots();
        let cfg = s.cfg;
        // Ceiling: drop the oldest audio back to the prebuffer depth.
        if cfg.ceiling > 0 && avail > cfg.ceiling {
            let drop_n = avail - cfg.prebuffer.min(avail);
            if let Ok(chunk) = s.cons.read_chunk(drop_n) {
                chunk.commit_all();
                s.shared
                    .trimmed_samples
                    .fetch_add(drop_n as u64, Ordering::Relaxed);
            }
        }
        let avail = s.cons.slots();
        if !s.primed {
            if avail >= cfg.prebuffer {
                s.primed = true;
            } else {
                out.fill(0.0);
                s.shared.playing.store(false, Ordering::Relaxed);
                return;
            }
        }
        s.shared.playing.store(true, Ordering::Relaxed);
        let take = out.len().min(avail);
        if take > 0
            && let Ok(chunk) = s.cons.read_chunk(take)
        {
            let (a, b) = chunk.as_slices();
            out[..a.len()].copy_from_slice(a);
            out[a.len()..a.len() + b.len()].copy_from_slice(b);
            chunk.commit_all();
        }
        if take < out.len() {
            out[take..].fill(0.0);
            // A source that is closed running dry is the end of it, not an underrun.
            if !s.shared.closed.load(Ordering::Acquire) {
                s.shared
                    .underrun_samples
                    .fetch_add((out.len() - take) as u64, Ordering::Relaxed);
                if cfg.prebuffer > 0 {
                    s.primed = false;
                    s.shared.underruns.fetch_add(1, Ordering::Relaxed);
                    s.shared.playing.store(false, Ordering::Relaxed);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mixer() -> (Mixer, MixerCore, Grave) {
        let (m, c, g, _r) = new_mixer(Arc::new(|| {}));
        (m, c, g)
    }

    fn peak(core: &mut MixerCore) -> f32 {
        let mut out = vec![0.0; 480];
        core.mix(&mut out);
        out.iter().fold(0.0f32, |a, v| a.max(v.abs()))
    }

    #[test]
    fn mumble_36_the_master_volume_is_applied_to_the_speech_it_belongs_to() {
        let (m, mut core, _g) = mixer();
        let mut src = m.add_source(SourceId("a".into()));
        src.push(&[0.5; 4_800]);
        assert!((peak(&mut core) - 0.5).abs() < 1e-6);
        m.set_master(0.5);
        assert!(
            (peak(&mut core) - 0.25).abs() < 1e-6,
            "half the master, half the level"
        );
        m.set_master(0.0);
        assert_eq!(peak(&mut core), 0.0);
        // The slider tops out at 200 %, and NaN is "1".
        m.set_master(9.0);
        assert_eq!(m.master(), 2.0);
        assert!((peak(&mut core) - 1.0).abs() < 1e-6);
        m.set_master(f32::NAN);
        assert_eq!(m.master(), 1.0);
    }

    #[test]
    fn mumble_18_deafen_is_silent_for_mumble_and_for_nothing_else() {
        let (m, mut core, _g) = mixer();
        let mut mumble = m.add_source(SourceId("m".into()));
        let mut call = m.add_source_in(
            SourceGroup::Conference,
            SourceId("c".into()),
            SourceConfig::default(),
        );
        mumble.push(&[0.4; 4_800]);
        call.push(&[0.2; 4_800]);
        m.set_deaf(true);
        let mut out = vec![0.0; 480];
        core.mix(&mut out);
        // Only the conference is left: Mumble's deafen did not touch it.
        assert!(
            out.iter().all(|v| (v - 0.2).abs() < 1e-6),
            "{:?}",
            &out[..4]
        );
        // Mumble's speech was consumed, not queued up behind the mute.
        assert_eq!(mumble.buffered(), 4_800 - 480);
        // A chime is the app's own sound and plays.
        assert!(m.play(vec![0.3f32; 480].into(), 1.0));
        m.set_group_deaf(SourceGroup::Conference, true);
        core.mix(&mut out);
        assert!(
            out.iter().all(|v| (v - 0.3).abs() < 1e-6),
            "{:?}",
            &out[..4]
        );
    }

    #[test]
    fn the_groups_have_their_own_master_and_chimes_have_none() {
        let (m, mut core, _g) = mixer();
        let mut mumble = m.add_source(SourceId("m".into()));
        let mut call = m.add_source_in(
            SourceGroup::Conference,
            SourceId("c".into()),
            SourceConfig::default(),
        );
        mumble.push(&[0.2; 4_800]);
        call.push(&[0.2; 4_800]);
        m.set_master(0.0);
        m.set_group_master(SourceGroup::Conference, 2.0);
        assert!(
            (peak(&mut core) - 0.4).abs() < 1e-6,
            "conference at 200 %, Mumble at 0"
        );
        assert_eq!(m.group_master(SourceGroup::Mumble), 0.0);
        // A chime is untouched by either master.
        assert!(m.play(vec![0.3f32; 480].into(), 1.0));
        let mut out = vec![0.0; 480];
        core.mix(&mut out);
        assert!(
            out.iter().all(|v| (v - 0.7).abs() < 1e-5),
            "{:?}",
            &out[..4]
        );
    }
}
