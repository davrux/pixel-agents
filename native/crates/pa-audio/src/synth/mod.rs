//! Synth ports of `sound.ts` and `raceSound.ts`, rendered into buffers (SCENE-53, SCENE-65,
//! CONFERENCE-67).
//!
//! The browser synthesises its chimes and race sounds with WebAudio nodes; native does the same
//! arithmetic on plain buffers: [`wave`] is Chromium's band-limited oscillator, [`automation`] the
//! `AudioParam` timeline, [`biquad`] the band-pass of the tyre noise. A one-shot is rendered once,
//! off the audio thread, into a [`Buffer`] that the mixer plays; the engine note is a streaming
//! voice ([`race::RaceSound`]) the mixer runs inside the callback.
//!
//! `tests/synth_oracle.rs` replays every program against what the real TypeScript rendered in
//! Chromium's OfflineAudioContext and fails above -60 dB of error.

pub mod automation;
pub mod biquad;
pub mod race;
pub mod wave;

pub use wave::Wave;

/// A rendered mono 48 kHz buffer.
pub type Buffer = Vec<f32>;

/// The synth's sample rate (the engine's).
pub const RATE: u32 = 48_000;

/// One synthesized note: when (seconds from the start of the buffer), how long, how loud, what
/// shape. `sound.ts`'s `Note`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Note {
    /// Frequency in Hz.
    pub freq: f32,
    /// Start offset in seconds.
    pub start: f64,
    /// Duration in seconds.
    pub dur: f64,
    /// Peak level before the master volume.
    pub vol: f32,
    /// Oscillator shape.
    pub wave: Wave,
}

impl Note {
    /// A sine note.
    pub const fn sine(freq: f32, start: f64, dur: f64, vol: f32) -> Self {
        Self {
            freq,
            start,
            dur,
            vol,
            wave: Wave::Sine,
        }
    }
    /// A note of a given shape.
    pub const fn new(freq: f32, start: f64, dur: f64, vol: f32, wave: Wave) -> Self {
        Self {
            freq,
            start,
            dur,
            vol,
            wave,
        }
    }
}

/// Frames in a Web Audio render quantum.
pub const QUANTUM: usize = 128;
/// An `OscillatorNode`'s default frequency.
const DEFAULT_FREQ: f32 = 440.0;

/// `TimeToSampleFrame`: a time in seconds to the first frame at or after it. Rounded UP: 0.07 s is
/// 3360.0000000000005 frames in double arithmetic, and the browser starts that note a frame late.
pub(crate) fn frame_at(t: f64) -> usize {
    (t.max(0.0) * f64::from(RATE)).ceil() as usize
}

/// How faithfully to reproduce what Chromium's OfflineAudioContext renders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Fidelity {
    /// Every note sounds at its own pitch from its first frame. What the app plays (DEV-29).
    #[default]
    Clean,
    /// Also reproduces Chromium's onset artifact: an oscillator that starts part-way into a
    /// 128-frame render quantum plays the rest of that quantum at the default 440 Hz (at most
    /// 2.7 ms). For the oracle test only, so that everything else in the synth can be held to the
    /// browser's render at -60 dB.
    ChromiumOnset,
}

/// Renders notes into one buffer exactly as `sound.ts`'s `note()` does: peak = `vol * volume`
/// (nothing at all when that is not positive), a gain that starts at the peak and ramps
/// exponentially to 0.001 over the note, an oscillator that runs from the note's start to its end.
///
/// The buffer is as long as the last note ends.
pub fn render_notes(notes: &[Note], volume: f32) -> Buffer {
    render_notes_with(notes, volume, Fidelity::Clean)
}

/// [`render_notes`] with a choice of [`Fidelity`].
pub fn render_notes_with(notes: &[Note], volume: f32, fidelity: Fidelity) -> Buffer {
    let mut out: Buffer = Vec::new();
    for n in notes {
        let peak = n.vol * volume;
        if peak.is_nan() || peak <= 0.0 {
            continue;
        }
        let (start, end) = (frame_at(n.start), stop_frame_at(n.start + n.dur));
        if end > out.len() {
            out.resize(end, 0.0);
        }
        let mut osc = wave::Oscillator::new(n.wave);
        let mut gain = automation::Param::new(1.0, 4);
        gain.set_value_at(n.start, peak);
        gain.exponential_ramp_to(n.start + n.dur, 0.001);
        // The frequency is one `setValueAtTime` and nothing else. Chromium evaluates it per frame,
        // but an oscillator that starts part-way into a render quantum reads those per-frame
        // values from the QUANTUM's first frame instead of its own: for the rest of that quantum
        // frame `i` of the note gets the value of quantum frame `i`, i.e. the default 440 Hz until
        // the event's own offset. A note that starts on a quantum boundary is unaffected. Only
        // `Fidelity::ChromiumOnset` reproduces this.
        let first_quantum_end = (start / QUANTUM + 1) * QUANTUM;
        let shift = start % QUANTUM;
        for (f, slot) in out.iter_mut().enumerate().take(end).skip(start) {
            let t = f as f64 / f64::from(RATE);
            let read_at = if fidelity == Fidelity::ChromiumOnset && f < first_quantum_end {
                f - shift
            } else {
                f
            };
            let freq = if read_at >= start {
                n.freq
            } else {
                DEFAULT_FREQ
            };
            *slot += osc.next(freq) * gain.value_at(t);
        }
    }
    out
}

/// The frame an oscillator stops at: rounded to nearest, where a start is rounded up.
pub(crate) fn stop_frame_at(t: f64) -> usize {
    (t.max(0.0) * f64::from(RATE)).round() as usize
}

// ---------------------------------------------------------------------------------- chimes

const DONE: [Note; 2] = [
    Note::sine(659.25, 0.0, 0.18, 0.14),
    Note::sine(1318.51, 0.1, 0.18, 0.14),
];
const PERMISSION: [Note; 2] = [
    Note::sine(880.0, 0.0, 0.15, 0.12),
    Note::sine(659.25, 0.12, 0.15, 0.12),
];

/// The "done" chime (`playDoneSound`): E5 then E6 a tenth of a second later (SCENE-53/65).
pub fn chime(volume: f32) -> Buffer {
    render_notes(&DONE, volume)
}

/// The "permission" tap (`playPermissionSound`): A5 then E5.
pub fn permission_chime(volume: f32) -> Buffer {
    render_notes(&PERMISSION, volume)
}

/// A single sine note with the chime envelope (`note(freq, 0, dur, vol)`).
pub fn note(freq_hz: f32, dur_s: f32, volume: f32) -> Buffer {
    render_notes(&[Note::sine(freq_hz, 0.0, f64::from(dur_s), 1.0)], volume)
}

// ---------------------------------------------------------------------------------- reactions

/// A conference reaction: wire id and its jingle (`conference/reactions.ts`, CONFERENCE-67).
#[derive(Debug, Clone, Copy)]
pub struct Reaction {
    /// Wire id.
    pub id: &'static str,
    /// The motif.
    pub notes: &'static [Note],
}

const V: f32 = 0.1;

/// The five reaction jingles, in the picker's order.
pub const REACTIONS: [Reaction; 5] = [
    Reaction {
        id: "up",
        notes: &[
            Note::new(523.25, 0.0, 0.1, V, Wave::Triangle),
            Note::new(783.99, 0.09, 0.16, V, Wave::Triangle),
        ],
    },
    Reaction {
        id: "heart",
        notes: &[
            Note::new(659.25, 0.0, 0.18, V * 0.9, Wave::Sine),
            Note::new(987.77, 0.08, 0.3, V * 0.8, Wave::Sine),
        ],
    },
    Reaction {
        id: "laugh",
        notes: &[
            Note::new(880.0, 0.0, 0.07, V, Wave::Square),
            Note::new(1108.73, 0.08, 0.07, V, Wave::Square),
            Note::new(880.0, 0.16, 0.1, V, Wave::Square),
        ],
    },
    Reaction {
        id: "clap",
        notes: &[
            Note::new(1500.0, 0.0, 0.04, V * 0.8, Wave::Square),
            Note::new(1300.0, 0.07, 0.04, V * 0.8, Wave::Square),
            Note::new(1600.0, 0.13, 0.05, V * 0.8, Wave::Square),
        ],
    },
    Reaction {
        id: "party",
        notes: &[
            Note::new(523.25, 0.0, 0.07, V, Wave::Triangle),
            Note::new(659.25, 0.07, 0.07, V, Wave::Triangle),
            Note::new(783.99, 0.14, 0.07, V, Wave::Triangle),
            Note::new(1046.5, 0.21, 0.22, V, Wave::Triangle),
        ],
    },
];

/// The jingle of a reaction by wire id; `None` for an id from the network that is not one of ours.
pub fn reaction_notes(id: &str) -> Option<&'static [Note]> {
    REACTIONS.iter().find(|r| r.id == id).map(|r| r.notes)
}

/// The jingle of a reaction, rendered.
pub fn reaction_jingle(id: &str, volume: f32) -> Option<Buffer> {
    reaction_notes(id).map(|n| render_notes(n, volume))
}

// ---------------------------------------------------------------------------------- race one-shots

/// A square-wave blip with the chime envelope (`raceSound.ts`'s `blip`).
fn blips(notes: &[Note], volume: f32) -> Buffer {
    render_notes(notes, volume)
}

/// A lamp coming on, and the green one (`lightsBeep`): higher and longer so it is unmistakable.
pub fn lights_beep(go: bool, volume: f32) -> Buffer {
    if go {
        blips(&[Note::new(1046.5, 0.0, 0.5, 0.16, Wave::Square)], volume)
    } else {
        blips(&[Note::new(523.25, 0.0, 0.16, 0.12, Wave::Square)], volume)
    }
}

/// Crossing the line (`finishChime`): a fanfare for a win, one note for everybody else.
pub fn finish_chime(won: bool, volume: f32) -> Buffer {
    if won {
        blips(
            &[
                Note::new(659.25, 0.0, 0.14, 0.14, Wave::Square),
                Note::new(830.61, 0.13, 0.14, 0.14, Wave::Square),
                Note::new(987.77, 0.26, 0.3, 0.16, Wave::Square),
            ],
            volume,
        )
    } else {
        blips(&[Note::new(587.33, 0.0, 0.22, 0.11, Wave::Square)], volume)
    }
}

/// A new record (`recordChime`): two quick rising triangle notes.
pub fn record_chime(volume: f32) -> Buffer {
    blips(
        &[
            Note::new(880.0, 0.0, 0.1, 0.12, Wave::Triangle),
            Note::new(1318.51, 0.1, 0.22, 0.13, Wave::Triangle),
        ],
        volume,
    )
}

// ---------------------------------------------------------------------------------- noise

/// `mulberry32`, the generator the oracle installs as `Math.random`, so the engine's tyre noise
/// can be compared sample for sample. Production seeds it from the OS.
#[derive(Debug, Clone)]
pub struct Mulberry32 {
    state: i32,
}

impl Mulberry32 {
    /// A generator seeded like the oracle's.
    pub fn new(seed: u32) -> Self {
        Self { state: seed as i32 }
    }

    /// A seed from the process's random hasher keys (no extra dependency, not for secrets).
    pub fn from_entropy() -> Self {
        use std::hash::{BuildHasher, Hasher};
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(0x9E37_79B9_7F4A_7C15);
        Self::new(h.finish() as u32)
    }

    /// The next uniform value in `[0, 1)`: the TypeScript `Math.random()` of the oracle.
    pub fn next_f64(&mut self) -> f64 {
        self.state = self.state.wrapping_add(0x6d2b_79f5);
        let s = self.state;
        let mut t = (s ^ ((s as u32) >> 15) as i32).wrapping_mul(1 | s);
        t = t.wrapping_add((t ^ ((t as u32) >> 7) as i32).wrapping_mul(61 | t)) ^ t;
        f64::from((t ^ ((t as u32) >> 14) as i32) as u32) / 4_294_967_296.0
    }
}
