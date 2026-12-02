//! The engine: threads, streams and the handle everything else talks to.
//!
//! Three kinds of thread, none of them the caller's:
//!
//! * **control** (`pa-audio-ctl`) owns the cpal streams. It opens the playback stream when
//!   something is to be heard and lets it go after it has been idle, opens the capture stream
//!   with the first [`MicTap`], follows hot-plug (a changed device list must hold still for 750
//!   ms before anything is rebuilt, polled every 2 s while a stream is open or a picker watches),
//!   and checks stream health (a callback counter that stops for two checks rebuilds the stream).
//! * **dsp** (`pa-audio-dsp`) runs the capture chain on 10 ms frames and feeds the taps. The
//!   capture callback only moves samples into an `rtrb` ring; everything with a cost (the echo
//!   canceller, the neural filter) happens here.
//! * the cpal **callbacks**, which never lock, allocate or free: rings in, rings out.
//!
//! With `EngineConfig::null_devices` a virtual thread plays the part of both devices at a steady
//! 10 ms, so the whole engine runs, deterministically, on a machine with no audio hardware.

use crate::chain::{ChainProcessor, ChainShared};
use crate::device::{self, Dir};
use crate::mixer::{self, Grave, MixerCore, ReverseTap};
use crate::resample::MonoResampler;
use crate::synth::{self, Note};
use crate::{AudioError, CaptureChain, Devices, EngineConfig, EngineEvent, Mixer, apm};
use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{FromSample, Sample, SizedSample};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle, Thread};
use std::time::{Duration, Instant};

/// Hot-plug: a changed list must hold still this long before anything is rebuilt.
pub const DEVICE_SETTLE: Duration = Duration::from_millis(750);
/// Poll period for the device list and the stream health checks.
pub const HEALTH_PERIOD: Duration = Duration::from_secs(2);
/// At most this often a host that lost its sound server is replaced by a fresh one.
pub const HOST_RETRY: Duration = Duration::from_secs(10);
/// Consecutive health checks without the callbacks advancing before a stream counts as dead.
pub const HEALTH_STALL_CHECKS: u32 = 2;
/// Health checks between attempts to open a microphone that failed to open (about 10 s).
pub const MIC_RETRY_CHECKS: u32 = 5;
/// Attempts to bring a chosen speaker back after it failed, 2 s apart.
pub const SINK_RETRY_MAX: u32 = 5;
/// How long the playback stream stays open with nothing to play.
pub const OUTPUT_IDLE: Duration = Duration::from_secs(3);
/// How long the capture stream stays open after the last tap went away.
pub const CAPTURE_LINGER: Duration = Duration::from_millis(500);

/// The engine's entry point.
pub struct AudioEngine {
    _private: (),
}

// ------------------------------------------------------------------------------------ commands

enum Ctl {
    SetInput(Option<String>, Sender<Result<(), AudioError>>),
    SetOutput(Option<String>, Sender<Result<(), AudioError>>),
    EnsureOutput,
    CaptureAcquire,
    CaptureRelease,
    Watch(bool),
    Refresh(Sender<Devices>),
    StreamFailed(Dir),
    Shutdown,
}

enum Dsp {
    Tap {
        prod: Producer<f32>,
        frame_len: usize,
    },
    Source(CaptureSource),
    Clear,
    Shutdown,
}

/// What the DSP thread reads microphone samples from: the ring a stream (real or virtual) fills.
struct CaptureSource {
    cons: Consumer<f32>,
    /// Device rate; resampled to 48 kHz when it differs.
    rate: u32,
}

#[derive(Debug, Clone, Default)]
struct Active {
    input: Option<String>,
    output: Option<String>,
}

struct Inner {
    ctl: Sender<Ctl>,
    dsp: Sender<Dsp>,
    dsp_thread: Thread,
    ctl_thread: Thread,
    mixer: Mixer,
    chain: CaptureChain,
    devices: Arc<Mutex<Devices>>,
    active: Arc<Mutex<Active>>,
    sound: Arc<SoundState>,
    inject: Mutex<Producer<f32>>,
    dsp_frames_dropped: Arc<AtomicU64>,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

impl Inner {
    fn send_ctl(&self, c: Ctl) {
        let _ = self.ctl.send(c);
        self.ctl_thread.unpark();
    }
    fn send_dsp(&self, c: Dsp) {
        let _ = self.dsp.send(c);
        self.dsp_thread.unpark();
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        let _ = self.ctl.send(Ctl::Shutdown);
        self.ctl_thread.unpark();
        let _ = self.dsp.send(Dsp::Shutdown);
        self.dsp_thread.unpark();
        let threads = std::mem::take(&mut *self.threads.lock().unwrap_or_else(|e| e.into_inner()));
        for t in threads {
            let _ = t.join();
        }
    }
}

impl AudioEngine {
    /// Starts the engine threads. No device is opened here (UI-91): playback opens when something
    /// is to be heard, capture with the first [`MicTap`].
    pub fn start(cfg: EngineConfig) -> Result<(EngineHandle, Receiver<EngineEvent>), AudioError> {
        let (ev_tx, ev_rx) = mpsc::channel();
        let (ctl_tx, ctl_rx) = mpsc::channel();
        let (dsp_tx, dsp_rx) = mpsc::channel();
        let chain_shared = Arc::new(ChainShared::new());
        let chain = CaptureChain::from_shared(chain_shared.clone());
        chain.set_deepfilter_model(cfg.deepfilter_model.clone());
        let backend = cfg.apm.unwrap_or_else(apm::default_backend);
        let processor = ChainProcessor::new(chain_shared.clone(), backend)?;

        let ctl_waker: Arc<Mutex<Option<Thread>>> = Arc::new(Mutex::new(None));
        let wake_tx = ctl_tx.clone();
        let wake_thread = ctl_waker.clone();
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            let _ = wake_tx.send(Ctl::EnsureOutput);
            if let Some(t) = wake_thread.lock().ok().and_then(|g| g.clone()) {
                t.unpark();
            }
        });
        let (mixer, core, grave, reverse) = mixer::new_mixer(wake);

        let (inject_tx, inject_rx) = RingBuffer::new(crate::SAMPLE_RATE as usize * 2);
        let dropped = Arc::new(AtomicU64::new(0));

        // DSP thread first: the capture callbacks need its `Thread` to wake it.
        let ev_dsp = ev_tx.clone();
        let dsp_join = {
            let dropped = dropped.clone();
            thread::Builder::new()
                .name("pa-audio-dsp".into())
                .spawn(move || dsp_main(dsp_rx, processor, reverse, dropped, ev_dsp))
                .map_err(|e| AudioError::Backend(e.to_string()))?
        };
        let dsp_thread = dsp_join.thread().clone();

        let devices = Arc::new(Mutex::new(Devices::default()));
        let active = Arc::new(Mutex::new(Active::default()));
        let ctl_join = {
            let state = Control::new(
                cfg.clone(),
                core,
                grave,
                mixer.clone(),
                dsp_tx.clone(),
                dsp_thread.clone(),
                ev_tx,
                ctl_tx.clone(),
                devices.clone(),
                active.clone(),
                inject_rx,
            );
            thread::Builder::new()
                .name("pa-audio-ctl".into())
                .spawn(move || state.run(ctl_rx))
                .map_err(|e| AudioError::Backend(e.to_string()))?
        };
        let ctl_thread = ctl_join.thread().clone();
        if let Ok(mut w) = ctl_waker.lock() {
            *w = Some(ctl_thread.clone());
        }

        let inner = Arc::new(Inner {
            ctl: ctl_tx,
            dsp: dsp_tx,
            dsp_thread,
            ctl_thread,
            mixer,
            chain,
            devices,
            active,
            sound: Arc::new(SoundState::new()),
            inject: Mutex::new(inject_tx),
            dsp_frames_dropped: dropped,
            threads: Mutex::new(vec![ctl_join, dsp_join]),
        });
        Ok((EngineHandle { inner }, ev_rx))
    }
}

/// Cheap, cloneable control handle. The engine stops when the last clone is dropped.
#[derive(Clone)]
pub struct EngineHandle {
    inner: Arc<Inner>,
}

impl EngineHandle {
    /// The device lists as of the last settled poll. The engine lists once as it starts (and
    /// reports that list as [`EngineEvent::DevicesChanged`]), so this is empty only for the
    /// moment before that; after it the list is kept current while a stream is open or
    /// [`Self::watch_devices`] is on. [`Self::refresh_devices`] looks now.
    pub fn devices(&self) -> Devices {
        self.inner
            .devices
            .lock()
            .map(|d| d.clone())
            .unwrap_or_default()
    }

    /// Enumerates the devices now (blocks for the enumeration, never opens a device).
    pub fn refresh_devices(&self) -> Devices {
        let (tx, rx) = mpsc::channel();
        self.inner.send_ctl(Ctl::Refresh(tx));
        rx.recv_timeout(Duration::from_secs(10)).unwrap_or_default()
    }

    /// The device ids actually in use: `(input, output)`; `None` while a stream is closed.
    pub fn active_devices(&self) -> (Option<String>, Option<String>) {
        let a = self
            .inner
            .active
            .lock()
            .map(|a| a.clone())
            .unwrap_or_default();
        (a.input, a.output)
    }

    /// Keeps the device list polled even with no stream open (a picker is showing). Costs a
    /// device enumeration every two seconds, so switch it off again.
    pub fn watch_devices(&self, on: bool) {
        self.inner.send_ctl(Ctl::Watch(on));
    }

    /// Switches input live (no gap longer than one block); `None` = the system default. With no
    /// capture running it only records the choice. If the new device cannot be opened the old
    /// one keeps working and the error is returned.
    pub fn set_input(&self, id: Option<String>) -> Result<(), AudioError> {
        let (tx, rx) = mpsc::channel();
        self.inner.send_ctl(Ctl::SetInput(id, tx));
        rx.recv_timeout(Duration::from_secs(30))
            .unwrap_or_else(|_| Err(AudioError::Backend("engine stopped".into())))
    }

    /// Selects output; `None` = the system default. If the chosen device fails the default plays
    /// meanwhile and the choice is retried up to five times, two seconds apart.
    pub fn set_output(&self, id: Option<String>) -> Result<(), AudioError> {
        let (tx, rx) = mpsc::channel();
        self.inner.send_ctl(Ctl::SetOutput(id, tx));
        rx.recv_timeout(Duration::from_secs(30))
            .unwrap_or_else(|_| Err(AudioError::Backend("engine stopped".into())))
    }

    /// The capture chain.
    pub fn capture(&self) -> CaptureChain {
        self.inner.chain.clone()
    }

    /// The mixer.
    pub fn mixer(&self) -> Mixer {
        self.inner.mixer.clone()
    }

    /// The chimes and race sound, behind the viewer's sound setting.
    pub fn sound(&self) -> Sound {
        Sound {
            inner: self.inner.clone(),
        }
    }

    /// A tap of processed microphone frames of `frame_len` samples (960 for Mumble, 480 for
    /// LiveKit). Opens the capture stream if it is not open; dropping the last tap closes it.
    pub fn mic_tap(&self, frame_len: usize) -> MicTap {
        let frame_len = frame_len.clamp(1, 9_600);
        // Half a second of frames (at least 8).
        let frames = (crate::SAMPLE_RATE as usize / 2 / frame_len).max(8);
        let (prod, cons) = RingBuffer::new(frames * frame_len);
        self.inner.send_dsp(Dsp::Tap { prod, frame_len });
        self.inner.send_ctl(Ctl::CaptureAcquire);
        MicTap {
            cons,
            frame_len,
            inner: self.inner.clone(),
        }
    }

    /// Feeds samples to the virtual microphone (only with `EngineConfig::null_devices`): what the
    /// capture chain hears instead of a device. Returns how many were taken.
    pub fn inject_capture(&self, samples: &[f32]) -> usize {
        match self.inner.inject.lock() {
            Ok(mut p) => mixer::push_slice(&mut p, samples),
            Err(_) => 0,
        }
    }

    /// Microphone frames the DSP thread had to drop because a tap's ring was full.
    pub fn dropped_tap_frames(&self) -> u64 {
        self.inner.dsp_frames_dropped.load(Ordering::Relaxed)
    }

    /// Frames (10 ms) the capture chain has processed.
    pub fn capture_frames(&self) -> u64 {
        self.inner.chain.shared.frames.load(Ordering::Relaxed)
    }
}

/// Consumer end of processed microphone frames. Dropping it releases the capture stream.
pub struct MicTap {
    cons: Consumer<f32>,
    frame_len: usize,
    inner: Arc<Inner>,
}

impl MicTap {
    /// Pops one frame of exactly `frame_len` samples if one is available (never blocks);
    /// `out` must be that long.
    pub fn pop(&mut self, out: &mut [f32]) -> bool {
        if out.len() != self.frame_len || self.cons.slots() < self.frame_len {
            return false;
        }
        match self.cons.read_chunk(self.frame_len) {
            Ok(chunk) => {
                let (a, b) = chunk.as_slices();
                out[..a.len()].copy_from_slice(a);
                out[a.len()..].copy_from_slice(b);
                chunk.commit_all();
                true
            }
            Err(_) => false,
        }
    }

    /// Frames waiting.
    pub fn available(&self) -> usize {
        self.cons.slots() / self.frame_len
    }

    /// The frame length this tap delivers.
    pub fn frame_len(&self) -> usize {
        self.frame_len
    }
}

impl Drop for MicTap {
    fn drop(&mut self) {
        self.inner.send_ctl(Ctl::CaptureRelease);
    }
}

// ------------------------------------------------------------------------------------ sound

struct SoundState {
    enabled: AtomicBool,
    volume: AtomicU32,
}

impl SoundState {
    fn new() -> Self {
        Self {
            enabled: AtomicBool::new(true),
            volume: AtomicU32::new(1f32.to_bits()),
        }
    }
    fn volume(&self) -> f32 {
        f32::from_bits(self.volume.load(Ordering::Relaxed))
    }
}

/// The app's own sounds behind the viewer's sound setting (`sound.ts`): the gate, the master
/// volume, the chimes and the race sound. Nothing here opens a device until a sound is played.
#[derive(Clone)]
pub struct Sound {
    inner: Arc<Inner>,
}

impl Sound {
    /// The sound setting. Switching it off silences the race voice at once: an engine note has no
    /// natural end and nothing else would stop it (`silenceRace`).
    pub fn set_enabled(&self, on: bool) {
        self.inner.sound.enabled.store(on, Ordering::Relaxed);
        if !on {
            self.race().silence();
        }
    }

    /// Whether sound is on.
    pub fn enabled(&self) -> bool {
        self.inner.sound.enabled.load(Ordering::Relaxed)
    }

    /// The master volume 0..=1 (`setAlertVolume` clamps; a non-finite value is ignored).
    pub fn set_volume(&self, v: f32) {
        if v.is_finite() {
            self.inner
                .sound
                .volume
                .store(v.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        }
    }

    /// The master volume.
    pub fn volume(&self) -> f32 {
        self.inner.sound.volume()
    }

    /// `soundEnabled ? alertVolume : 0`.
    pub fn current_volume(&self) -> f32 {
        if self.enabled() { self.volume() } else { 0.0 }
    }

    /// Browsers need a gesture before audio plays; natively there is no such rule. Kept as the call
    /// point `unlockAudio()` had: it does nothing, and in particular does not open a device.
    pub fn unlock(&self) {}

    fn play_buffer(&self, buf: synth::Buffer) -> bool {
        if buf.is_empty() || !self.enabled() {
            return false;
        }
        // The notes carry the volume already; no group master applies to a one-shot.
        self.inner.mixer.play(buf.into(), 1.0)
    }

    /// The "done" chime (`playDoneSound`).
    pub fn play_done(&self) -> bool {
        self.enabled() && self.play_buffer(synth::chime(self.volume()))
    }

    /// The "permission" chime (`playPermissionSound`).
    pub fn play_permission(&self) -> bool {
        self.enabled() && self.play_buffer(synth::permission_chime(self.volume()))
    }

    /// A little motif (`playNotes`), through the same gate and volume.
    pub fn play_notes(&self, notes: &[Note]) -> bool {
        self.enabled() && self.play_buffer(synth::render_notes(notes, self.volume()))
    }

    /// A conference reaction's jingle by wire id; false for an id that is not one of ours.
    pub fn play_reaction(&self, id: &str) -> bool {
        match synth::reaction_notes(id) {
            Some(notes) => self.play_notes(notes),
            None => false,
        }
    }

    /// A lamp coming on, or the green one (`lightsBeep`).
    pub fn lights_beep(&self, go: bool) -> bool {
        self.enabled() && self.play_buffer(synth::lights_beep(go, self.volume()))
    }

    /// Crossing the line (`finishChime`).
    pub fn finish_chime(&self, won: bool) -> bool {
        self.enabled() && self.play_buffer(synth::finish_chime(won, self.volume()))
    }

    /// A new record (`recordChime`).
    pub fn record_chime(&self) -> bool {
        self.enabled() && self.play_buffer(synth::record_chime(self.volume()))
    }

    /// The kart you are driving, as a sound.
    pub fn race(&self) -> RaceHandle {
        RaceHandle {
            inner: self.inner.clone(),
        }
    }
}

/// The engine note and tyre noise (`EngineSound`). It must go quiet: every path that stops driving
/// has to reach [`RaceHandle::silence`].
#[derive(Clone)]
pub struct RaceHandle {
    inner: Arc<Inner>,
}

impl RaceHandle {
    /// Follows the car (`EngineSound.update`, starting the engine on first use). `speed` is px/s,
    /// `top` its maximum. Does nothing while sound is off.
    pub fn update(&self, speed: f32, top: f32, sliding: bool) {
        let sound = &self.inner.sound;
        if !sound.enabled.load(Ordering::Relaxed) {
            return;
        }
        let Ok(c) = self.inner.mixer.race_control() else {
            return;
        };
        let starting = !c.running();
        if starting {
            c.start();
        }
        c.update(speed, top, sliding, sound.volume());
        // The control block only sets atomics; the callback applies them. With the output closed
        // (the engine idled it a few seconds after the last sound, or a device failed) nobody is
        // there to apply anything, so getting back into the kart made no noise until some other
        // sound happened to reopen the output. Ask for it on every start, and, while the voice is
        // wanted but not yet sounding, again at a slow rate (a failing device is not to be
        // hammered at frame rate).
        if (starting || !self.inner.mixer.race_sounding()) && c.may_wake(starting) {
            self.inner.mixer.wake();
        }
    }

    /// Silences the engine and lets it go (`silenceRace`); safe when it is not running.
    pub fn silence(&self) {
        let c = self.inner.mixer.race.lock().ok().and_then(|g| g.clone());
        if let Some(c) = c {
            c.stop();
        }
    }

    /// Whether the engine is sounding.
    pub fn running(&self) -> bool {
        self.inner
            .mixer
            .race
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .is_some_and(|c| c.running())
    }
}

// ------------------------------------------------------------------------------------ dsp thread

/// A tap as the DSP thread sees it.
struct TapOut {
    prod: Producer<f32>,
    frame_len: usize,
    acc: Vec<f32>,
}

fn dsp_main(
    rx: Receiver<Dsp>,
    mut chain: ChainProcessor,
    mut reverse: ReverseTap,
    dropped: Arc<AtomicU64>,
    events: Sender<EngineEvent>,
) {
    let mut taps: Vec<TapOut> = Vec::new();
    let mut source: Option<CaptureSource> = None;
    let mut resampler: Option<MonoResampler> = None;
    // 48 kHz samples waiting to make a 10 ms frame.
    let mut acc = [0f32; apm::FRAME];
    let mut acc_len = 0usize;
    let mut raw = vec![0f32; 4_096];
    let mut far = [0f32; apm::FRAME];
    loop {
        let mut shutdown = false;
        while let Ok(cmd) = rx.try_recv() {
            match cmd {
                Dsp::Tap { prod, frame_len } => taps.push(TapOut {
                    prod,
                    frame_len,
                    acc: Vec::with_capacity(frame_len),
                }),
                Dsp::Source(mut new) => {
                    // Make-before-break: finish what the old source already captured, then move
                    // on; whatever the new one gathered while both ran overlaps it and is dropped.
                    if let Some(old) = source.as_mut() {
                        pump(old, &mut resampler, &mut raw, &mut |s| {
                            feed(
                                s,
                                &mut acc,
                                &mut acc_len,
                                &mut chain,
                                &mut reverse,
                                &mut far,
                                &mut taps,
                                &dropped,
                            )
                        });
                    }
                    let backlog = new.cons.slots();
                    if let Ok(chunk) = new.cons.read_chunk(backlog) {
                        chunk.commit_all();
                    }
                    resampler = if new.rate == crate::SAMPLE_RATE {
                        None
                    } else {
                        MonoResampler::new(
                            new.rate,
                            crate::SAMPLE_RATE,
                            (new.rate as usize / 100).max(1),
                        )
                        .ok()
                    };
                    source = Some(new);
                }
                Dsp::Clear => {
                    source = None;
                    resampler = None;
                    acc_len = 0;
                    taps.retain(|t| !t.prod.is_abandoned());
                }
                Dsp::Shutdown => shutdown = true,
            }
        }
        if shutdown {
            return;
        }
        taps.retain(|t| !t.prod.is_abandoned());
        if let Some(reason) = chain.take_filter_error() {
            let _ = events.send(EngineEvent::NoiseFilterUnavailable(reason));
        }
        let mut worked = false;
        if let Some(src) = source.as_mut() {
            worked = pump(src, &mut resampler, &mut raw, &mut |s| {
                feed(
                    s,
                    &mut acc,
                    &mut acc_len,
                    &mut chain,
                    &mut reverse,
                    &mut far,
                    &mut taps,
                    &dropped,
                )
            });
        }
        if !worked {
            if source.is_some() {
                // The capture callback wakes this thread with every block; the timeout is a net.
                thread::park_timeout(Duration::from_millis(20));
            } else {
                // Nothing to process and nobody to wake it but a command: sleep outright.
                thread::park();
            }
        }
    }
}

/// Reads what the source has and hands it, at 48 kHz, to `sink`. True if anything moved.
fn pump(
    src: &mut CaptureSource,
    resampler: &mut Option<MonoResampler>,
    raw: &mut [f32],
    sink: &mut dyn FnMut(&[f32]),
) -> bool {
    let mut moved = false;
    loop {
        let n = src.cons.slots().min(raw.len());
        if n == 0 {
            return moved;
        }
        let Ok(chunk) = src.cons.read_chunk(n) else {
            return moved;
        };
        let (a, b) = chunk.as_slices();
        raw[..a.len()].copy_from_slice(a);
        raw[a.len()..n].copy_from_slice(b);
        chunk.commit_all();
        moved = true;
        match resampler.as_mut() {
            None => sink(&raw[..n]),
            Some(rs) => rs.process(&raw[..n], sink),
        }
    }
}

/// Accumulates 48 kHz samples into 10 ms frames; each full frame goes through the chain and out to
/// the taps.
#[allow(clippy::too_many_arguments)]
fn feed(
    mut samples: &[f32],
    acc: &mut [f32; apm::FRAME],
    acc_len: &mut usize,
    chain: &mut ChainProcessor,
    reverse: &mut ReverseTap,
    far: &mut [f32; apm::FRAME],
    taps: &mut [TapOut],
    dropped: &AtomicU64,
) {
    while !samples.is_empty() {
        let take = (apm::FRAME - *acc_len).min(samples.len());
        acc[*acc_len..*acc_len + take].copy_from_slice(&samples[..take]);
        *acc_len += take;
        samples = &samples[take..];
        if *acc_len < apm::FRAME {
            return;
        }
        *acc_len = 0;
        // The far end first, a frame per frame. A backlog beyond three frames is stale (the
        // speakers ran while nobody listened) and would put the echo path at the wrong delay.
        while reverse.cons.slots() > 3 * apm::FRAME {
            if let Ok(chunk) = reverse.cons.read_chunk(apm::FRAME) {
                chunk.commit_all();
            }
        }
        if reverse.cons.slots() >= apm::FRAME
            && let Ok(chunk) = reverse.cons.read_chunk(apm::FRAME)
        {
            let (a, b) = chunk.as_slices();
            far[..a.len()].copy_from_slice(a);
            far[a.len()..].copy_from_slice(b);
            chunk.commit_all();
            chain.process_reverse(far);
        }
        chain.process_capture(acc);
        for t in taps.iter_mut() {
            let mut rest: &[f32] = &acc[..];
            while !rest.is_empty() {
                let n = (t.frame_len - t.acc.len()).min(rest.len());
                t.acc.extend_from_slice(&rest[..n]);
                rest = &rest[n..];
                if t.acc.len() == t.frame_len {
                    if t.prod.slots() >= t.frame_len {
                        mixer::push_slice(&mut t.prod, &t.acc);
                    } else {
                        dropped.fetch_add(1, Ordering::Relaxed);
                    }
                    t.acc.clear();
                }
            }
        }
    }
}

// ------------------------------------------------------------------------------------ control

/// An open stream: a cpal one, or the virtual clock standing in for a device.
/// The variants are held only for their `Drop`, which stops the stream.
#[allow(dead_code)]
enum Open {
    Cpal(cpal::Stream),
    Virtual(Virtual),
}

impl Open {
    /// Asks a stream that stopped delivering to run again (the OS may have suspended it).
    fn resume(&self) {
        match self {
            Open::Cpal(s) => {
                let _ = s.play();
            }
            Open::Virtual(v) => {
                v.resumes.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

struct Virtual {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
    /// Times the health check asked this stream to run again (what `Open::resume` does to a cpal
    /// stream; counted so the tests can see it).
    resumes: Arc<AtomicU32>,
}

impl Drop for Virtual {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(j) = self.join.take() {
            j.thread().unpark();
            let _ = j.join();
        }
    }
}

struct OutStream {
    _open: Open,
    /// The device id actually in use.
    id: String,
    last_blocks: u64,
    stalls: u32,
    idle_since: Option<Instant>,
}

struct InStream {
    _open: Open,
    id: String,
    /// Callbacks counted by the stream itself (the health check).
    counter: Arc<AtomicU64>,
    last_count: u64,
    stalls: u32,
}

struct Control {
    cfg: EngineConfig,
    host: Option<cpal::Host>,
    core: Arc<Mutex<MixerCore>>,
    grave: Grave,
    mixer: Mixer,
    dsp: Sender<Dsp>,
    dsp_thread: Thread,
    events: Sender<EngineEvent>,
    ctl: Sender<Ctl>,
    devices: Arc<Mutex<Devices>>,
    active: Arc<Mutex<Active>>,
    inject: Arc<Mutex<Consumer<f32>>>,
    // wanted
    want_input: Option<String>,
    want_output: Option<String>,
    capture_refs: usize,
    capture_released_at: Option<Instant>,
    watching: bool,
    // state
    out: Option<OutStream>,
    inp: Option<InStream>,
    reverse_flag: Arc<AtomicBool>,
    last_list: Option<Devices>,
    pending: Option<(Devices, Instant)>,
    all_ids: Vec<String>,
    /// Not before this is a stale host replaced again (see [`HOST_RETRY`]).
    host_retry: Instant,
    next_tick: Instant,
    last_health: Instant,
    sink_retries: u32,
    mic_retry_in: u32,
    mic_failed: bool,
    /// Test hook: a NAMED output device cannot be opened (the default still can).
    #[cfg(test)]
    fail_named_output: bool,
    /// Test hook: no input device can be opened.
    #[cfg(test)]
    fail_input: bool,
    /// Test hook: a NAMED output resolves and then fails to BUILD, i.e. after the stream that was
    /// playing has been let go (an exclusive device that is busy).
    #[cfg(test)]
    fail_named_build: bool,
    /// Test hook: how many times a NAMED output was asked for.
    #[cfg(test)]
    named_output_attempts: u32,
}

impl Control {
    #[allow(clippy::too_many_arguments)]
    fn new(
        cfg: EngineConfig,
        core: MixerCore,
        grave: Grave,
        mixer: Mixer,
        dsp: Sender<Dsp>,
        dsp_thread: Thread,
        events: Sender<EngineEvent>,
        ctl: Sender<Ctl>,
        devices: Arc<Mutex<Devices>>,
        active: Arc<Mutex<Active>>,
        inject: Consumer<f32>,
    ) -> Self {
        let host = if cfg.null_devices {
            None
        } else {
            Some(device::host(cfg.direct_devices))
        };
        let reverse_flag = core.reverse_flag();
        Self {
            want_input: cfg.input.clone(),
            want_output: cfg.output.clone(),
            cfg,
            host,
            core: Arc::new(Mutex::new(core)),
            grave,
            mixer,
            dsp,
            dsp_thread,
            events,
            ctl,
            devices,
            active,
            inject: Arc::new(Mutex::new(inject)),
            capture_refs: 0,
            capture_released_at: None,
            watching: false,
            out: None,
            inp: None,
            reverse_flag,
            last_list: None,
            pending: None,
            all_ids: Vec::new(),
            host_retry: Instant::now(),
            next_tick: Instant::now() + HEALTH_PERIOD,
            last_health: Instant::now(),
            sink_retries: 0,
            mic_retry_in: 0,
            mic_failed: false,
            #[cfg(test)]
            fail_named_output: false,
            #[cfg(test)]
            fail_input: false,
            #[cfg(test)]
            fail_named_build: false,
            #[cfg(test)]
            named_output_attempts: 0,
        }
    }

    fn emit(&self, e: EngineEvent) {
        let _ = self.events.send(e);
    }

    fn publish_active(&self) {
        let a = Active {
            input: self.inp.as_ref().map(|i| i.id.clone()),
            output: self.out.as_ref().map(|o| o.id.clone()),
        };
        let changed = self.active.lock().map(|mut g| {
            let changed = g.input != a.input || g.output != a.output;
            *g = a.clone();
            changed
        });
        if changed.unwrap_or(false) {
            self.emit(EngineEvent::ActiveDevices {
                input: a.input,
                output: a.output,
            });
        }
    }

    fn needs_tick(&self) -> bool {
        self.out.is_some()
            || self.inp.is_some()
            || self.watching
            || self.pending.is_some()
            || self.sink_retries > 0
            || self.mic_failed
            // Something waits to be heard and nothing is open: look again each beat.
            || self.mixer.busy()
    }

    fn run(mut self, rx: Receiver<Ctl>) {
        // The list exists from the start, and is announced: a picker drawn before any stream is
        // open has nothing else to go on (the polls only run while something is open or watched),
        // and a listener that copied the empty list of a just-started engine would keep it.
        if self.host.is_some() {
            let list = self.enumerate_now();
            self.emit(EngineEvent::DevicesChanged(list));
        }
        loop {
            // Sleep until the next thing that is due: a tick, an idle close, or a command.
            let now = Instant::now();
            let mut deadline: Option<Instant> = self.needs_tick().then_some(self.next_tick);
            if let Some(t) = self.capture_released_at.map(|t| t + CAPTURE_LINGER) {
                deadline = Some(deadline.map_or(t, |d| d.min(t)));
            }
            let cmd = match deadline {
                Some(d) => match rx.recv_timeout(d.saturating_duration_since(now)) {
                    Ok(c) => Some(c),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                },
                None => match rx.recv() {
                    Ok(c) => Some(c),
                    Err(_) => return,
                },
            };
            if let Some(cmd) = cmd {
                if !self.handle(cmd) {
                    return;
                }
                // Drain whatever else is queued before looking at the clock.
                while let Ok(c) = rx.try_recv() {
                    if !self.handle(c) {
                        return;
                    }
                }
            }
            self.grave.sweep();
            let now = Instant::now();
            if let Some(t) = self.capture_released_at
                && now >= t + CAPTURE_LINGER
                && self.capture_refs == 0
            {
                self.close_input();
                self.capture_released_at = None;
            }
            if self.needs_tick() && now >= self.next_tick {
                self.tick(now);
            }
        }
    }

    /// Returns false on shutdown.
    fn handle(&mut self, cmd: Ctl) -> bool {
        match cmd {
            Ctl::Shutdown => {
                self.close_output();
                self.close_input();
                return false;
            }
            Ctl::EnsureOutput => {
                if self.out.is_none()
                    && let Err(e) = self.open_output_chosen()
                {
                    self.emit(EngineEvent::Error(format!("output: {e}")));
                }
                if let Some(o) = self.out.as_mut() {
                    o.idle_since = None;
                }
            }
            Ctl::CaptureAcquire => {
                self.capture_refs += 1;
                self.capture_released_at = None;
                if self.inp.is_none() {
                    self.open_input_chosen();
                }
                // The far end only matters while somebody listens.
                self.reverse_flag.store(true, Ordering::Relaxed);
                self.schedule_tick();
            }
            Ctl::CaptureRelease => {
                self.capture_refs = self.capture_refs.saturating_sub(1);
                if self.capture_refs == 0 {
                    self.capture_released_at = Some(Instant::now());
                    self.reverse_flag.store(false, Ordering::Relaxed);
                }
            }
            Ctl::Watch(on) => {
                self.watching = on;
                if on {
                    self.poll_devices(Instant::now());
                    self.schedule_tick();
                }
            }
            Ctl::Refresh(reply) => {
                let list = self.enumerate_now();
                let _ = reply.send(list);
            }
            Ctl::SetInput(id, reply) => {
                let r = self.set_input(id);
                let _ = reply.send(r);
            }
            Ctl::SetOutput(id, reply) => {
                let r = self.set_output(id);
                let _ = reply.send(r);
            }
            Ctl::StreamFailed(dir) => self.stream_failed(dir),
        }
        true
    }

    fn schedule_tick(&mut self) {
        let due = Instant::now() + HEALTH_PERIOD;
        if self.next_tick < Instant::now() || !self.needs_tick() {
            self.next_tick = due;
        }
    }

    // ------------------------------------------------------------------ enumeration

    fn enumerate_now(&mut self) -> Devices {
        let Some(host) = self.host.as_ref() else {
            return Devices::default();
        };
        let list = device::enumerate(host, self.cfg.list_all_devices);
        self.all_ids = device::all_ids(host);
        if let Ok(mut d) = self.devices.lock() {
            *d = list.clone();
        }
        self.last_list = Some(list.clone());
        list
    }

    /// One poll: a changed list is held for the settle time and committed once it has not moved.
    fn poll_devices(&mut self, now: Instant) {
        // A restarted sound server leaves this host with a dead connection, and a server that
        // started after the client leaves it on the ALSA fallback: both are a new host away from
        // working. Its devices then arrive as an ordinary change of the list.
        if !self.cfg.direct_devices
            && now >= self.host_retry
            && self.host.as_ref().is_some_and(device::is_stale)
        {
            self.host = Some(device::host(false));
            self.host_retry = now + HOST_RETRY;
        }
        let Some(host) = self.host.as_ref() else {
            return;
        };
        let list = device::enumerate(host, self.cfg.list_all_devices);
        let all = device::all_ids(host);
        if self.last_list.is_none() {
            self.all_ids = all;
            if let Ok(mut d) = self.devices.lock() {
                *d = list.clone();
            }
            self.last_list = Some(list);
            return;
        }
        let differs = self.last_list.as_ref() != Some(&list) || self.all_ids != all;
        match (&self.pending, differs) {
            (None, true) => self.pending = Some((list, now)),
            (Some((p, since)), true) => {
                if *p != list {
                    self.pending = Some((list, now));
                } else if now.duration_since(*since) >= DEVICE_SETTLE {
                    self.all_ids = all;
                    self.commit_list(list);
                }
            }
            (Some(_), false) => self.pending = None,
            (None, false) => {}
        }
    }

    fn commit_list(&mut self, list: Devices) {
        self.pending = None;
        self.last_list = Some(list.clone());
        if let Ok(mut d) = self.devices.lock() {
            *d = list.clone();
        }
        self.emit(EngineEvent::DevicesChanged(list));
        self.reconcile();
    }

    /// After the list moved: bring a chosen device back, or leave one that is gone. Only the side
    /// that moved is rebuilt.
    fn reconcile(&mut self) {
        let present = |ids: &[String], id: &str| ids.iter().any(|i| i == id);
        // What the system calls its default now. A stream that plays or records "the default"
        // (nothing chosen, or the chosen device is away) is opened on one concrete device, and a
        // sound server leaves it there when the person picks another default in their mixer.
        let listed_default =
            |l: &[crate::DeviceInfo]| l.iter().find(|d| d.is_default).map(|d| d.id.clone());
        let (default_out, default_in) = self.last_list.as_ref().map_or((None, None), |l| {
            (listed_default(&l.outputs), listed_default(&l.inputs))
        });
        // Output.
        if let Some(out) = &self.out {
            match &self.want_output {
                Some(want) if present(&self.all_ids, want) && out.id != *want => {
                    let want = want.clone();
                    // Back from the dead, or newly plugged in: take it up. If it refuses, the
                    // stream that is playing stays (open_output keeps it until the new device
                    // resolves) and the retry loop gets its turns.
                    if self.open_output_or_default(Some(&want)).is_err() {
                        self.sink_retries = SINK_RETRY_MAX;
                    }
                }
                Some(want) if out.id == *want && !present(&self.all_ids, want) => {
                    // Gone: the default plays. Nothing is retried while it is absent; the list
                    // changing again is what brings it back (the branch above).
                    let _ = self.open_output_or_default(None);
                    self.sink_retries = 0;
                }
                want => {
                    let on_choice = want.as_deref() == Some(out.id.as_str());
                    if !on_choice && default_out.as_ref().is_some_and(|d| *d != out.id) {
                        // The default moved: follow it. The stream that plays stays until the
                        // new device has resolved.
                        let _ = self.open_output(None);
                    }
                }
            }
        }
        // Input.
        if self.inp.is_some() {
            let cur = self.inp.as_ref().map(|i| i.id.clone()).unwrap_or_default();
            match self.want_input.clone() {
                Some(want) if present(&self.all_ids, &want) && cur != want => {
                    let _ = self.switch_input(Some(&want));
                }
                Some(want) if cur == want && !present(&self.all_ids, &want) => {
                    let _ = self.switch_input(None);
                }
                want => {
                    let on_choice = want.as_deref() == Some(cur.as_str());
                    if !on_choice && default_in.as_ref().is_some_and(|d| *d != cur) {
                        let _ = self.switch_input(None);
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------------ tick

    fn tick(&mut self, now: Instant) {
        self.poll_devices(now);
        // While a change settles the list is looked at again sooner; health checks keep their
        // own two-second beat via `last_health`.
        self.next_tick = now
            + if self.pending.is_some() {
                DEVICE_SETTLE
            } else {
                HEALTH_PERIOD
            };
        if now.duration_since(self.last_health) + Duration::from_millis(50) >= HEALTH_PERIOD {
            self.last_health = now;
            self.health_checks(now);
        }
    }

    fn health_checks(&mut self, now: Instant) {
        // The output stream: callbacks must keep arriving.
        let blocks = self.mixer.blocks();
        let mut rebuild_out = false;
        if let Some(o) = self.out.as_mut() {
            if blocks == o.last_blocks {
                o.stalls += 1;
                // A suspended graph is resumed before it is given up on.
                if o.stalls == 1 {
                    o._open.resume();
                }
            } else {
                o.stalls = 0;
                o.last_blocks = blocks;
            }
            rebuild_out = o.stalls >= HEALTH_STALL_CHECKS;
            // Idle: nothing to play and nobody listening.
            if self.mixer.busy() || self.capture_refs > 0 {
                o.idle_since = None;
            } else if o.idle_since.is_none() {
                o.idle_since = Some(now);
            }
        }
        if rebuild_out {
            let want = self.want_output.clone();
            let _ = self.open_output_or_default(want.as_deref());
        }
        let close_idle = self
            .out
            .as_ref()
            .and_then(|o| o.idle_since)
            .is_some_and(|t| now.duration_since(t) >= OUTPUT_IDLE);
        if close_idle {
            self.close_output();
        }
        // Something is waiting to be heard and no stream is open (both the chosen speaker and the
        // default failed): look again.
        if self.out.is_none() && self.mixer.busy() {
            let _ = self.open_output_chosen();
        }
        // A chosen speaker that refused to open: try again, five times, two seconds apart
        // (`applyContextSink`). A speaker that is not in the list at all is not retried, exactly as
        // the TS does not: retrying cannot help, and the device list changing is what brings it
        // back (`reconcile`).
        if self.sink_retries > 0 && self.out.is_some() {
            match self.want_output.clone() {
                Some(want) if self.out.as_ref().is_some_and(|o| o.id != want) => {
                    if self.known_absent(&want) {
                        self.sink_retries = 0;
                    } else {
                        self.sink_retries -= 1;
                        if self.open_output_or_default(Some(&want)).is_ok() {
                            self.sink_retries = 0;
                        }
                    }
                }
                _ => self.sink_retries = 0,
            }
        }
        // The input stream.
        let mut rebuild_in = false;
        if let Some(i) = self.inp.as_mut() {
            let c = i.counter.load(Ordering::Relaxed);
            if c == i.last_count {
                i.stalls += 1;
                if i.stalls == 1 {
                    i._open.resume();
                }
            } else {
                i.stalls = 0;
                i.last_count = c;
            }
            rebuild_in = i.stalls >= HEALTH_STALL_CHECKS;
        }
        if rebuild_in {
            // Whatever the rebuild made of the microphone, the retry count starts at the next check
            // (`open_input_chosen` sets it on failure).
            self.rebuild_input();
        } else {
            self.retry_microphone();
        }
    }

    fn retry_microphone(&mut self) {
        // A microphone that failed to open is tried again on every fifth check
        // (`checkAudioHealth`: `--micRetryIn <= 0` with the counter starting at five, so the fifth
        // check is the one that retries); any check that finds nothing to retry resets the count.
        if self.mic_failed && self.capture_refs > 0 && self.inp.is_none() {
            self.mic_retry_in = self.mic_retry_in.saturating_sub(1);
            if self.mic_retry_in == 0 {
                self.mic_retry_in = MIC_RETRY_CHECKS;
                self.open_input_chosen();
            }
        } else {
            self.mic_retry_in = MIC_RETRY_CHECKS;
        }
    }

    /// Whether the host's last settled listing does not contain `id` (false while no listing
    /// exists, so "not looked yet" is never taken for "gone").
    fn known_absent(&self, id: &str) -> bool {
        self.last_list.is_some() && !self.all_ids.iter().any(|i| i == id)
    }

    // ------------------------------------------------------------------ output

    fn open_output_chosen(&mut self) -> Result<(), AudioError> {
        let want = self.want_output.clone();
        match self.open_output_or_default(want.as_deref()) {
            Ok(()) => Ok(()),
            Err(e) if want.is_some() => {
                // While the chosen one fails, the system default plays.
                self.sink_retries = SINK_RETRY_MAX;
                if self.out.is_some() { Ok(()) } else { Err(e) }
            }
            Err(e) => Err(e),
        }
    }

    /// Opens `id` and, if that fails with nothing left playing, the system default instead. The
    /// error is the chosen device's, so the caller still knows it did not get what it asked for.
    fn open_output_or_default(&mut self, id: Option<&str>) -> Result<(), AudioError> {
        let r = self.open_output(id);
        if r.is_err() && id.is_some() && self.out.is_none() {
            let _ = self.open_output(None);
        }
        r
    }

    fn close_output(&mut self) {
        self.out = None;
        // Nothing is open to put back on the chosen device; the next open starts from the choice.
        self.sink_retries = 0;
        self.reverse_flag.store(false, Ordering::Relaxed);
        self.publish_active();
    }

    fn open_output(&mut self, id: Option<&str>) -> Result<(), AudioError> {
        // Resolve the device BEFORE touching the stream that is playing: a chosen headset that is
        // not there must not take the working default down with it (MUMBLE-38).
        enum Target {
            Virtual(String),
            Device(Box<cpal::Device>, device::Chosen, String),
        }
        let target = if self.cfg.null_devices {
            #[cfg(test)]
            {
                self.named_output_attempts += u32::from(id.is_some());
                if self.fail_named_output && id.is_some() {
                    return Err(AudioError::NoDevice(id.unwrap_or_default().to_string()));
                }
            }
            Target::Virtual(id.unwrap_or("virtual:output").to_string())
        } else {
            let host = self
                .host
                .as_ref()
                .ok_or_else(|| AudioError::Backend("no host".into()))?;
            let dev = match id {
                Some(i) => {
                    device::find(host, i).ok_or_else(|| AudioError::NoDevice(i.to_string()))?
                }
                None => device::default_device(host, Dir::Output)
                    .ok_or_else(|| AudioError::NoDevice("default output".into()))?,
            };
            let dev_id = dev
                .id()
                .map(|i| i.to_string())
                .unwrap_or_else(|_| id.unwrap_or("default").to_string());
            let chosen = device::choose_config(&dev, Dir::Output)?;
            Target::Device(Box::new(dev), chosen, dev_id)
        };
        // The old stream goes first from here on: one device at a time on the playback side (an
        // exclusive device cannot be opened twice, and the mixer core, behind a try-lock the
        // callback never waits for, has exactly one caller).
        self.out = None;
        let built = match target {
            #[cfg(test)]
            Target::Virtual(id) if self.fail_named_build && id != "virtual:output" => {
                Err(AudioError::Backend(format!("{id} is busy")))
            }
            Target::Virtual(id) => Ok((Open::Virtual(spawn_virtual_output(self.core.clone())), id)),
            Target::Device(dev, chosen, dev_id) => {
                build_output(&dev, &chosen, self.core.clone(), self.ctl.clone())
                    .map(|s| (Open::Cpal(s), dev_id))
            }
        };
        let stream = match built {
            Ok(s) => s,
            Err(e) => {
                // The stream is gone and nothing replaced it: say so.
                self.publish_active();
                return Err(e);
            }
        };
        self.out = Some(OutStream {
            _open: stream.0,
            id: stream.1,
            last_blocks: self.mixer.blocks(),
            stalls: 0,
            idle_since: None,
        });
        self.schedule_tick();
        self.publish_active();
        Ok(())
    }

    fn set_output(&mut self, id: Option<String>) -> Result<(), AudioError> {
        self.want_output = id.clone();
        self.sink_retries = 0;
        if self.out.is_none() {
            return Ok(());
        }
        match self.open_output_or_default(id.as_deref()) {
            Ok(()) => Ok(()),
            Err(e) => {
                // Whatever was playing (or the default) goes on while the chosen one is retried.
                self.sink_retries = SINK_RETRY_MAX;
                self.schedule_tick();
                Err(e)
            }
        }
    }

    // ------------------------------------------------------------------ input

    fn close_input(&mut self) {
        self.inp = None;
        let _ = self.dsp.send(Dsp::Clear);
        self.dsp_thread.unpark();
        self.publish_active();
    }

    /// Opens the chosen microphone, or the default while the chosen one is not there.
    fn try_open_input_chosen(&mut self) -> Result<(), AudioError> {
        let want = self.want_input.clone();
        match self.switch_input(want.as_deref()) {
            Ok(()) => Ok(()),
            Err(e) if want.is_some() => self.switch_input(None).map_err(|_| e),
            Err(e) => Err(e),
        }
    }

    /// A stream whose callbacks stopped: open a fresh one before letting the old go (the chain
    /// never starves). An exclusive device (ALSA `hw`) refuses a second open while the stalled
    /// stream still holds it, so when that fails the stalled stream is let go and the open is
    /// tried alone; if THAT fails too the input is closed and `mic_failed` puts it on the
    /// every-fifth-check retry, which only runs while no stream is held.
    fn rebuild_input(&mut self) {
        if self.try_open_input_chosen().is_ok() {
            self.mic_failed = false;
            return;
        }
        self.inp = None;
        self.publish_active();
        self.open_input_chosen();
    }

    fn open_input_chosen(&mut self) {
        let r = self.try_open_input_chosen();
        match r {
            Ok(()) => self.mic_failed = false,
            Err(e) => {
                self.mic_failed = true;
                self.mic_retry_in = MIC_RETRY_CHECKS;
                self.emit(EngineEvent::Error(format!("microphone: {e}")));
                self.schedule_tick();
            }
        }
    }

    fn set_input(&mut self, id: Option<String>) -> Result<(), AudioError> {
        if self.inp.is_none() {
            self.want_input = id;
            return Ok(());
        }
        // Live switch: the old one keeps working if the new one cannot be opened.
        match self.switch_input(id.as_deref()) {
            Ok(()) => {
                self.want_input = id;
                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    /// Opens `id` (or the default) and hands it to the DSP thread; the previous stream is dropped
    /// only after the new one is delivering, so the chain never goes without samples.
    fn switch_input(&mut self, id: Option<&str>) -> Result<(), AudioError> {
        #[cfg(test)]
        if self.fail_input {
            return Err(AudioError::NoDevice("test: input refused".into()));
        }
        let (cons, rate, open, dev_id, counter) = if self.cfg.null_devices {
            let (prod, cons) = RingBuffer::new(crate::SAMPLE_RATE as usize);
            let counter = Arc::new(AtomicU64::new(0));
            let v = spawn_virtual_input(
                prod,
                self.inject.clone(),
                counter.clone(),
                self.dsp_thread.clone(),
            );
            (
                cons,
                crate::SAMPLE_RATE,
                Open::Virtual(v),
                "virtual:input".to_string(),
                counter,
            )
        } else {
            let host = self
                .host
                .as_ref()
                .ok_or_else(|| AudioError::Backend("no host".into()))?;
            let dev = match id {
                Some(i) => {
                    device::find(host, i).ok_or_else(|| AudioError::NoDevice(i.to_string()))?
                }
                None => device::default_device(host, Dir::Input)
                    .ok_or_else(|| AudioError::NoDevice("default input".into()))?,
            };
            let dev_id = dev
                .id()
                .map(|i| i.to_string())
                .unwrap_or_else(|_| id.unwrap_or("default").to_string());
            let chosen = device::choose_config(&dev, Dir::Input)?;
            let (prod, cons) = RingBuffer::new(chosen.config.sample_rate as usize * 2);
            let counter = Arc::new(AtomicU64::new(0));
            let s = build_input(
                &dev,
                &chosen,
                prod,
                counter.clone(),
                self.dsp_thread.clone(),
                self.ctl.clone(),
            )?;
            (
                cons,
                chosen.config.sample_rate,
                Open::Cpal(s),
                dev_id,
                counter,
            )
        };
        // Wait (briefly) for the new stream to deliver a block before the switch.
        if self.inp.is_some() {
            let t0 = Instant::now();
            while counter.load(Ordering::Relaxed) == 0 && t0.elapsed() < Duration::from_millis(500)
            {
                thread::sleep(Duration::from_millis(2));
            }
            if counter.load(Ordering::Relaxed) == 0 {
                return Err(AudioError::Backend(format!("{dev_id} delivers no audio")));
            }
        }
        let _ = self.dsp.send(Dsp::Source(CaptureSource { cons, rate }));
        self.dsp_thread.unpark();
        // Dropping the previous stream last.
        self.inp = Some(InStream {
            _open: open,
            id: dev_id,
            counter,
            last_count: 0,
            stalls: 0,
        });
        self.publish_active();
        Ok(())
    }

    fn stream_failed(&mut self, dir: Dir) {
        match dir {
            Dir::Output => {
                if self.out.is_some() {
                    self.out = None;
                    let want = self.want_output.clone();
                    // The unplugged device's replacement is the default, until the choice is back.
                    if self.open_output(None).is_err() {
                        self.emit(EngineEvent::Error(
                            "output device lost and no default".into(),
                        ));
                    } else if want.is_some() {
                        self.sink_retries = SINK_RETRY_MAX;
                    }
                }
            }
            Dir::Input => {
                if self.inp.is_some() && self.capture_refs > 0 {
                    self.inp = None;
                    self.open_input_chosen();
                }
            }
        }
    }
}

// ------------------------------------------------------------------------------------ cpal streams

/// Allocations seen inside the cpal callbacks so far (only counted with feature `rt-check`).
#[cfg(feature = "rt-check")]
static CALLBACK_VIOLATIONS: AtomicU64 = AtomicU64::new(0);

/// How many times a cpal callback allocated or freed memory since the process started. Always 0
/// in a build without the `rt-check` feature (which is not counting).
pub fn callback_violations() -> u64 {
    #[cfg(feature = "rt-check")]
    {
        CALLBACK_VIOLATIONS.load(Ordering::Relaxed)
    }
    #[cfg(not(feature = "rt-check"))]
    {
        0
    }
}

/// Runs a callback body under `assert_no_alloc` in debug builds, where a binary that installs the
/// checking allocator turns a stray allocation into an abort (or, with `rt-check`, a count).
#[inline(always)]
fn rt<R>(f: impl FnOnce() -> R) -> R {
    #[cfg(all(debug_assertions, feature = "rt-check"))]
    {
        let before = assert_no_alloc::violation_count();
        let r = assert_no_alloc::assert_no_alloc(f);
        let after = assert_no_alloc::violation_count();
        if after > before {
            CALLBACK_VIOLATIONS.fetch_add(u64::from(after - before), Ordering::Relaxed);
        }
        r
    }
    #[cfg(all(debug_assertions, not(feature = "rt-check")))]
    {
        assert_no_alloc::assert_no_alloc(f)
    }
    #[cfg(not(debug_assertions))]
    {
        f()
    }
}

/// The playback callback's resampling path, on its own, for the tests: a mixer with one looping
/// source behind a [`Feed`] at `rate`, filled the way the cpal callback fills it (`rt` wrapper
/// included). Not part of the API.
#[doc(hidden)]
pub struct FeedProbe {
    feed: Feed,
    core: Arc<Mutex<MixerCore>>,
    _mixer: Mixer,
    _src: crate::mixer::SourceHandle,
}

#[doc(hidden)]
impl FeedProbe {
    /// A probe for a device at `rate` Hz.
    pub fn new(rate: u32) -> Result<Self, AudioError> {
        let (mixer, core, _grave, _rev) = mixer::new_mixer(Arc::new(|| {}));
        let mut src = mixer.add_source(crate::SourceId("probe".into()));
        src.push(&[0.25; 20_000]);
        Ok(Self {
            feed: Feed::new(rate)?,
            core: Arc::new(Mutex::new(core)),
            _mixer: mixer,
            _src: src,
        })
    }

    /// Fills `out` (device rate, mono) as one callback would.
    pub fn fill(&mut self, out: &mut [f32]) {
        let core = self.core.clone();
        rt(|| self.feed.fill(&core, out));
    }
}

/// Allocates inside the callback wrapper, on purpose: the test that proves the counter counts.
#[doc(hidden)]
pub fn rt_probe_allocate() {
    rt(|| drop(std::hint::black_box(Vec::<u8>::with_capacity(16))));
}

fn report(ctl: &Sender<Ctl>, dir: Dir, err: &cpal::Error) {
    use cpal::ErrorKind::*;
    if matches!(
        err.kind(),
        DeviceNotAvailable | StreamInvalidated | HostUnavailable
    ) {
        let _ = ctl.send(Ctl::StreamFailed(dir));
    }
}

fn build_output(
    dev: &cpal::Device,
    chosen: &device::Chosen,
    core: Arc<Mutex<MixerCore>>,
    ctl: Sender<Ctl>,
) -> Result<cpal::Stream, AudioError> {
    match chosen.format {
        cpal::SampleFormat::F32 => build_output_t::<f32>(dev, chosen, core, ctl),
        cpal::SampleFormat::I16 => build_output_t::<i16>(dev, chosen, core, ctl),
        cpal::SampleFormat::U16 => build_output_t::<u16>(dev, chosen, core, ctl),
        cpal::SampleFormat::I32 => build_output_t::<i32>(dev, chosen, core, ctl),
        f => Err(AudioError::Backend(format!(
            "unsupported sample format {f:?}"
        ))),
    }
}

/// Where the playback callback gets 48 kHz mono from; with a device at another rate a queue of
/// converted samples sits in between.
struct Feed {
    scratch: Vec<f32>,
    /// Resampler and the converted samples it has produced and the callback has not used yet.
    conv: Option<(MonoResampler, std::collections::VecDeque<f32>, Vec<f32>)>,
}

impl Feed {
    fn new(rate: u32) -> Result<Self, AudioError> {
        let conv = if rate == crate::SAMPLE_RATE {
            None
        } else {
            let rs = MonoResampler::new(crate::SAMPLE_RATE, rate, 480)?;
            Some((
                rs,
                std::collections::VecDeque::with_capacity(rate as usize / 2),
                vec![0.0; 480],
            ))
        };
        Ok(Self {
            scratch: vec![0.0; 4_096],
            conv,
        })
    }

    /// Fills `out` (mono, device rate) from the mixer.
    fn fill(&mut self, core: &Mutex<MixerCore>, out: &mut [f32]) {
        match self.conv.as_mut() {
            None => {
                let mut done = 0;
                while done < out.len() {
                    let n = (out.len() - done).min(self.scratch.len());
                    mix_into(core, &mut out[done..done + n]);
                    done += n;
                }
            }
            Some((rs, queue, block)) => {
                // The queue cannot grow in the callback, so a request bigger than half of it is
                // served in pieces: wanting more than the capacity holds used to leave the loop
                // below waiting for a length the queue could never reach (an 8 kHz device with a
                // large callback), i.e. spinning inside the audio thread.
                let cap = queue.capacity();
                let piece = (cap / 2).max(1);
                let mut done = 0;
                while done < out.len() {
                    let n = (out.len() - done).min(piece);
                    // Each pass adds a block's worth (always some, a converter chunk can be empty
                    // only while it fills) and the bound on passes is the block count it takes.
                    while queue.len() < n {
                        mix_into(core, &mut block[..]);
                        rs.process(&block[..], &mut |c| {
                            for v in c {
                                if queue.len() < cap {
                                    queue.push_back(*v);
                                }
                            }
                        });
                    }
                    for o in out[done..done + n].iter_mut() {
                        *o = queue.pop_front().unwrap_or(0.0);
                    }
                    done += n;
                }
            }
        }
    }
}

/// The callback's one touch of shared state: a try-lock that never waits.
fn mix_into(core: &Mutex<MixerCore>, out: &mut [f32]) {
    match core.try_lock() {
        Ok(mut c) => c.mix(out),
        Err(_) => out.fill(0.0),
    }
}

fn build_output_t<T>(
    dev: &cpal::Device,
    chosen: &device::Chosen,
    core: Arc<Mutex<MixerCore>>,
    ctl: Sender<Ctl>,
) -> Result<cpal::Stream, AudioError>
where
    T: SizedSample + FromSample<f32> + Send + 'static,
{
    let ch = chosen.config.channels as usize;
    let mut feed = Feed::new(chosen.config.sample_rate)?;
    let mut mono = vec![0f32; 8_192];
    let stream = dev
        .build_output_stream::<T, _, _>(
            chosen.config,
            move |data: &mut [T], _| {
                rt(|| {
                    let frames = data.len() / ch;
                    let mut done = 0;
                    while done < frames {
                        let n = (frames - done).min(mono.len());
                        feed.fill(&core, &mut mono[..n]);
                        for (i, s) in mono[..n].iter().enumerate() {
                            let v = T::from_sample(*s);
                            for c in 0..ch {
                                data[(done + i) * ch + c] = v;
                            }
                        }
                        done += n;
                    }
                })
            },
            move |e| report(&ctl, Dir::Output, &e),
            None,
        )
        .map_err(|e| AudioError::Backend(e.to_string()))?;
    stream
        .play()
        .map_err(|e| AudioError::Backend(e.to_string()))?;
    Ok(stream)
}

fn build_input(
    dev: &cpal::Device,
    chosen: &device::Chosen,
    prod: Producer<f32>,
    counter: Arc<AtomicU64>,
    wake: Thread,
    ctl: Sender<Ctl>,
) -> Result<cpal::Stream, AudioError> {
    match chosen.format {
        cpal::SampleFormat::F32 => build_input_t::<f32>(dev, chosen, prod, counter, wake, ctl),
        cpal::SampleFormat::I16 => build_input_t::<i16>(dev, chosen, prod, counter, wake, ctl),
        cpal::SampleFormat::U16 => build_input_t::<u16>(dev, chosen, prod, counter, wake, ctl),
        cpal::SampleFormat::I32 => build_input_t::<i32>(dev, chosen, prod, counter, wake, ctl),
        f => Err(AudioError::Backend(format!(
            "unsupported sample format {f:?}"
        ))),
    }
}

fn build_input_t<T>(
    dev: &cpal::Device,
    chosen: &device::Chosen,
    mut prod: Producer<f32>,
    counter: Arc<AtomicU64>,
    wake: Thread,
    ctl: Sender<Ctl>,
) -> Result<cpal::Stream, AudioError>
where
    T: SizedSample + Send + 'static,
    f32: FromSample<T>,
{
    let ch = chosen.config.channels as usize;
    let mut mono = [0f32; 1_024];
    let stream = dev
        .build_input_stream::<T, _, _>(
            chosen.config,
            move |data: &[T], _| {
                rt(|| {
                    // Downmix to mono (the average of the channels) and hand it to the DSP thread.
                    let mut fill = 0;
                    for frame in data.chunks_exact(ch) {
                        let mut acc = 0f32;
                        for s in frame {
                            acc += f32::from_sample(*s);
                        }
                        mono[fill] = acc / ch as f32;
                        fill += 1;
                        if fill == mono.len() {
                            mixer::push_slice(&mut prod, &mono[..fill]);
                            fill = 0;
                        }
                    }
                    if fill > 0 {
                        mixer::push_slice(&mut prod, &mono[..fill]);
                    }
                    counter.fetch_add(1, Ordering::Relaxed);
                    wake.unpark();
                })
            },
            move |e| report(&ctl, Dir::Input, &e),
            None,
        )
        .map_err(|e| AudioError::Backend(e.to_string()))?;
    stream
        .play()
        .map_err(|e| AudioError::Backend(e.to_string()))?;
    Ok(stream)
}

// ------------------------------------------------------------------------------------ virtual devices

fn spawn_virtual_output(core: Arc<Mutex<MixerCore>>) -> Virtual {
    let stop = Arc::new(AtomicBool::new(false));
    let s = stop.clone();
    let join = thread::Builder::new()
        .name("pa-audio-virtual-out".into())
        .spawn(move || {
            let mut buf = vec![0f32; apm::FRAME];
            let mut next = Instant::now();
            while !s.load(Ordering::Relaxed) {
                mix_into(&core, &mut buf);
                next += Duration::from_millis(10);
                let now = Instant::now();
                if next > now {
                    thread::park_timeout(next - now);
                } else if now - next > Duration::from_millis(200) {
                    next = now;
                }
            }
        })
        .ok();
    Virtual {
        stop,
        join,
        resumes: Arc::new(AtomicU32::new(0)),
    }
}

fn spawn_virtual_input(
    mut prod: Producer<f32>,
    feed: Arc<Mutex<Consumer<f32>>>,
    counter: Arc<AtomicU64>,
    wake: Thread,
) -> Virtual {
    let stop = Arc::new(AtomicBool::new(false));
    let s = stop.clone();
    let join = thread::Builder::new()
        .name("pa-audio-virtual-in".into())
        .spawn(move || {
            let mut buf = vec![0f32; apm::FRAME];
            let mut next = Instant::now();
            while !s.load(Ordering::Relaxed) {
                buf.fill(0.0);
                if let Ok(mut f) = feed.lock() {
                    let n = f.slots().min(buf.len());
                    if n > 0
                        && let Ok(chunk) = f.read_chunk(n)
                    {
                        let (a, b) = chunk.as_slices();
                        buf[..a.len()].copy_from_slice(a);
                        buf[a.len()..n].copy_from_slice(b);
                        chunk.commit_all();
                    }
                }
                mixer::push_slice(&mut prod, &buf);
                counter.fetch_add(1, Ordering::Relaxed);
                wake.unpark();
                next += Duration::from_millis(10);
                let now = Instant::now();
                if next > now {
                    thread::park_timeout(next - now);
                } else if now - next > Duration::from_millis(200) {
                    next = now;
                }
            }
        })
        .ok();
    Virtual {
        stop,
        join,
        resumes: Arc::new(AtomicU32::new(0)),
    }
}

// ------------------------------------------------------------------------------------ tests

/// The control thread's health logic, driven directly (no thread, no clock, no device): each test
/// builds a `Control` on the virtual devices and calls `health_checks` the way the 2 s beat does.
/// `fail_named_output` / `fail_input` stand in for a device that is listed and refuses to open.
#[cfg(test)]
mod tests {
    use super::*;

    struct Rig {
        c: Control,
        _ev: Receiver<EngineEvent>,
        _dsp: Receiver<Dsp>,
        _ctl: Receiver<Ctl>,
        _inject: Producer<f32>,
    }

    fn rig() -> Rig {
        let (mixer, core, grave, _rev) = mixer::new_mixer(Arc::new(|| {}));
        let (ev_tx, ev_rx) = mpsc::channel();
        let (dsp_tx, dsp_rx) = mpsc::channel();
        let (ctl_tx, ctl_rx) = mpsc::channel();
        let (inject_tx, inject_rx) = RingBuffer::new(4_800);
        let c = Control::new(
            EngineConfig {
                null_devices: true,
                ..Default::default()
            },
            core,
            grave,
            mixer,
            dsp_tx,
            thread::current(),
            ev_tx,
            ctl_tx,
            Arc::new(Mutex::new(Devices::default())),
            Arc::new(Mutex::new(Active::default())),
            inject_rx,
        );
        Rig {
            c,
            _ev: ev_rx,
            _dsp: dsp_rx,
            _ctl: ctl_rx,
            _inject: inject_tx,
        }
    }

    /// A stream that never delivers: no thread, so no callback ever counts.
    fn dead() -> (Virtual, Arc<AtomicBool>, Arc<AtomicU32>) {
        let stop = Arc::new(AtomicBool::new(false));
        let resumes = Arc::new(AtomicU32::new(0));
        (
            Virtual {
                stop: stop.clone(),
                join: None,
                resumes: resumes.clone(),
            },
            stop,
            resumes,
        )
    }

    /// The `n`th health check, two seconds after the previous, with a short real pause so a live
    /// virtual stream gets its callbacks in between.
    fn check(c: &mut Control, t0: Instant, n: u32) {
        thread::sleep(Duration::from_millis(40));
        c.health_checks(t0 + HEALTH_PERIOD * n);
    }

    fn id_of(c: &Control) -> Option<String> {
        c.out.as_ref().map(|o| o.id.clone())
    }

    #[test]
    fn mumble_39_a_stalled_output_is_resumed_once_then_rebuilt_on_the_second_check() {
        let mut r = rig();
        let c = &mut r.c;
        c.capture_refs = 1; // keeps the output from idling out of the way
        let (v, stopped, resumes) = dead();
        c.out = Some(OutStream {
            _open: Open::Virtual(v),
            id: "virtual:output".into(),
            last_blocks: c.mixer.blocks(),
            stalls: 0,
            idle_since: None,
        });
        let t0 = Instant::now();
        check(c, t0, 1);
        assert_eq!(
            resumes.load(Ordering::Relaxed),
            1,
            "resumed on the first stall"
        );
        assert!(!stopped.load(Ordering::Relaxed), "not given up on yet");
        check(c, t0, 2);
        assert_eq!(resumes.load(Ordering::Relaxed), 1, "resume is not repeated");
        assert!(stopped.load(Ordering::Relaxed), "rebuilt after two checks");
        assert_eq!(c.out.as_ref().map(|o| o.stalls), Some(0));
        // The fresh stream delivers: it is left alone.
        check(c, t0, 3);
        check(c, t0, 4);
        assert_eq!(c.out.as_ref().map(|o| o.stalls), Some(0));
    }

    #[test]
    fn mumble_39_a_stalled_input_is_resumed_then_rebuilt() {
        let mut r = rig();
        let c = &mut r.c;
        c.capture_refs = 1;
        let (v, stopped, resumes) = dead();
        c.inp = Some(InStream {
            _open: Open::Virtual(v),
            id: "virtual:input".into(),
            counter: Arc::new(AtomicU64::new(0)),
            last_count: 0,
            stalls: 0,
        });
        let t0 = Instant::now();
        check(c, t0, 1);
        assert_eq!(resumes.load(Ordering::Relaxed), 1);
        assert!(!stopped.load(Ordering::Relaxed));
        check(c, t0, 2);
        assert!(
            stopped.load(Ordering::Relaxed),
            "rebuilt on the second stalled check"
        );
        assert!(c.inp.is_some() && !c.mic_failed);
        check(c, t0, 3);
        assert_eq!(
            c.inp.as_ref().map(|i| i.stalls),
            Some(0),
            "the new stream delivers"
        );
    }

    /// The rebuild is make-before-break on the same device, which an exclusive device (ALSA `hw`)
    /// refuses. Then the stalled stream is let go and the open tried alone; if that fails as well
    /// the retry loop, which only runs while nothing is held, takes over.
    #[test]
    fn mumble_39_a_stalled_input_that_cannot_be_reopened_hands_over_to_the_retry() {
        let mut r = rig();
        let c = &mut r.c;
        c.capture_refs = 1;
        let (v, stopped, _) = dead();
        c.inp = Some(InStream {
            _open: Open::Virtual(v),
            id: "virtual:input".into(),
            counter: Arc::new(AtomicU64::new(0)),
            last_count: 0,
            stalls: 0,
        });
        c.fail_input = true;
        let t0 = Instant::now();
        check(c, t0, 1);
        check(c, t0, 2);
        assert!(
            stopped.load(Ordering::Relaxed),
            "the stalled stream was let go"
        );
        assert!(c.inp.is_none(), "nothing is held, so the retry can run");
        assert!(c.mic_failed);
        // Recovery depends on the retry now: every fifth check, starting from the failure.
        c.fail_input = false;
        for n in 3..=6 {
            check(c, t0, n);
            assert!(c.inp.is_none(), "check {n}: too early");
        }
        check(c, t0, 7);
        assert!(c.inp.is_some(), "the fifth check after the failure retries");
        assert!(!c.mic_failed);
    }

    #[test]
    fn mumble_39_a_microphone_that_failed_to_open_is_retried_on_the_fifth_check() {
        let mut r = rig();
        let c = &mut r.c;
        c.fail_input = true;
        assert!(c.handle(Ctl::CaptureAcquire));
        assert!(c.inp.is_none() && c.mic_failed);
        let t0 = Instant::now();
        // The device is still gone on checks 1-5: five attempts would have been made if it
        // retried every check, so count what happens when it comes back at check 4.
        for n in 1..=3 {
            check(c, t0, n);
        }
        c.fail_input = false;
        check(c, t0, 4);
        assert!(
            c.inp.is_none(),
            "the fourth check does not retry (the TS retries on the fifth)"
        );
        check(c, t0, 5);
        assert!(c.inp.is_some(), "the fifth check retries");
        assert!(!c.mic_failed);
    }

    #[test]
    fn mumble_39_the_retry_count_starts_over_when_nothing_is_failing() {
        let mut r = rig();
        let c = &mut r.c;
        c.fail_input = true;
        assert!(c.handle(Ctl::CaptureAcquire));
        let t0 = Instant::now();
        check(c, t0, 1);
        check(c, t0, 2);
        // The tap goes away for a check, which resets the count (the TS's `else` branch).
        assert!(c.handle(Ctl::CaptureRelease));
        check(c, t0, 3);
        assert!(c.handle(Ctl::CaptureAcquire));
        c.fail_input = false;
        for n in 4..=7 {
            check(c, t0, n);
            assert!(c.inp.is_none(), "check {n}");
        }
        check(c, t0, 8);
        assert!(c.inp.is_some());
    }

    fn with_chosen_output(name: &str, in_list: bool) -> Rig {
        let mut r = rig();
        let c = &mut r.c;
        c.want_output = Some(name.into());
        c.fail_named_output = true;
        c.last_list = Some(Devices::default());
        c.all_ids = if in_list {
            vec![name.to_string()]
        } else {
            vec![]
        };
        c.capture_refs = 1; // not idle
        c.handle(Ctl::EnsureOutput);
        r
    }

    #[test]
    fn mumble_38_a_listed_speaker_that_refuses_is_retried_five_times_two_seconds_apart() {
        let mut r = with_chosen_output("headset", true);
        let c = &mut r.c;
        assert_eq!(
            id_of(c).as_deref(),
            Some("virtual:output"),
            "the default plays meanwhile"
        );
        assert_eq!(c.named_output_attempts, 1);
        assert_eq!(c.sink_retries, SINK_RETRY_MAX);
        let t0 = Instant::now();
        for n in 1..=SINK_RETRY_MAX {
            check(c, t0, n);
            assert_eq!(c.named_output_attempts, 1 + n, "one attempt per check");
            assert_eq!(
                id_of(c).as_deref(),
                Some("virtual:output"),
                "the default is still playing"
            );
        }
        assert_eq!(c.sink_retries, 0);
        for n in 6..=9 {
            check(c, t0, n);
        }
        assert_eq!(c.named_output_attempts, 6, "five retries and no more");
        assert!(c.out.is_some());
    }

    #[test]
    fn mumble_38_the_chosen_speaker_takes_over_when_a_retry_succeeds() {
        let mut r = with_chosen_output("headset", true);
        let c = &mut r.c;
        let t0 = Instant::now();
        check(c, t0, 1);
        c.fail_named_output = false;
        check(c, t0, 2);
        assert_eq!(id_of(c).as_deref(), Some("headset"));
        assert_eq!(c.sink_retries, 0);
        let attempts = c.named_output_attempts;
        check(c, t0, 3);
        assert_eq!(
            c.named_output_attempts, attempts,
            "nothing is retried once it is open"
        );
    }

    /// The case of a stored headset that is unplugged at launch: the TS does not retry a speaker
    /// the list does not have; the device list changing is what brings it back.
    #[test]
    fn mumble_38_a_speaker_that_is_not_there_is_not_retried_and_the_default_keeps_playing() {
        let mut r = with_chosen_output("headset", false);
        let c = &mut r.c;
        assert_eq!(id_of(c).as_deref(), Some("virtual:output"));
        let t0 = Instant::now();
        let blocks = c.mixer.blocks();
        for n in 1..=8 {
            check(c, t0, n);
            assert!(c.out.is_some(), "check {n}: the default was dropped");
        }
        assert_eq!(
            c.named_output_attempts, 1,
            "no retry while the device is absent"
        );
        assert_eq!(c.sink_retries, 0);
        assert!(
            c.mixer.blocks() > blocks,
            "the default kept producing audio"
        );
        // It is plugged in: the list moves and reconcile takes it up.
        c.fail_named_output = false;
        c.all_ids = vec!["headset".into()];
        c.reconcile();
        assert_eq!(id_of(c).as_deref(), Some("headset"));
        // And unplugged again: back to the default, with no retries owed.
        c.all_ids = vec![];
        c.reconcile();
        assert_eq!(id_of(c).as_deref(), Some("virtual:output"));
        assert_eq!(c.sink_retries, 0);
    }

    #[test]
    fn mumble_38_a_failed_reopen_leaves_the_stream_that_was_playing() {
        let mut r = rig();
        let c = &mut r.c;
        c.handle(Ctl::EnsureOutput);
        assert_eq!(id_of(c).as_deref(), Some("virtual:output"));
        c.fail_named_output = true;
        assert!(c.set_output(Some("nowhere".into())).is_err());
        assert_eq!(id_of(c).as_deref(), Some("virtual:output"));
        assert_eq!(
            c.active
                .lock()
                .map(|a| a.output.clone())
                .unwrap_or_default()
                .as_deref(),
            Some("virtual:output"),
            "the published device is the one actually in use"
        );
    }

    /// The other way a reopen can fail: the device resolves, the old stream is already gone, and
    /// building the new one fails. The default must be back, and what is published must be true.
    #[test]
    fn mumble_38_a_build_that_fails_after_the_old_stream_went_falls_back_to_the_default() {
        let mut r = rig();
        let c = &mut r.c;
        c.handle(Ctl::EnsureOutput);
        c.fail_named_build = true;
        assert!(c.set_output(Some("busy-headset".into())).is_err());
        assert_eq!(
            id_of(c).as_deref(),
            Some("virtual:output"),
            "the default is playing"
        );
        assert_eq!(c.sink_retries, SINK_RETRY_MAX);
        assert_eq!(
            c.active
                .lock()
                .map(|a| a.output.clone())
                .unwrap_or_default()
                .as_deref(),
            Some("virtual:output")
        );
    }

    #[test]
    fn a_playback_request_bigger_than_the_queue_terminates() {
        // An 8 kHz device with a callback of 8192 frames wants more than the queue (rate / 2 = 4000)
        // holds. The fill used to wait for a length the queue could never reach.
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut p = FeedProbe::new(8_000).unwrap();
            let mut out = vec![0f32; 8_192];
            p.fill(&mut out);
            let _ = tx.send(out);
        });
        let out = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the playback callback spun");
        assert_eq!(out.len(), 8_192);
        // The probe's source holds a steady 0.25 for about 3 000 output frames at 8 kHz; the
        // converter passes it on after its own start-up, so the level shows up in the first part.
        let peak = out[..4_000].iter().fold(0f32, |a, v| a.max(v.abs()));
        assert!((peak - 0.25).abs() < 0.08, "peak {peak}");
        assert!(out.iter().all(|v| v.is_finite()));
    }
}
