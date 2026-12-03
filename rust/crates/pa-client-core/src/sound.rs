//! Sound effects: the agent chimes (`client/src/sound.ts`) and the race (`raceSound.ts`), behind
//! one gate — the account's `soundEnabled` and `alertVolume` in [`ViewerSettings`].
//!
//! A part of the client never plays a sound itself: it writes a [`PlaySound`] (one-shots) or sets
//! [`EngineNote`] (the continuous engine of the car you drive), and this module plays them.
//! Everything is synthesised, as in the TypeScript, so there are no audio files to fetch.
//!
//! **Browser:** WebAudio, one shared `AudioContext`, notes and the engine graph built exactly as
//! the TypeScript built them.
//!
//! **Desktop:** the shared `pa-audio` engine ([`crate::audio::AudioEngineRes`]), whose synth is the
//! port of the same two TypeScript files; the account's gate and volume are pushed into it. No
//! engine (no audio device stack) = silence.
//!
//! The rule from `raceSound.ts` that matters most: **it must go quiet.** The engine runs only while
//! [`EngineNote`] is `Some`; the race HUD clears it on every path that stops driving, and sound
//! switched off silences it here.

use bevy::prelude::*;

use crate::settings::ViewerSettings;

/// A one-shot sound.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sound {
    /// An agent of ours finished (`bubble` → `waiting`): the rising two-note chime.
    Done,
    /// An agent of ours asks for permission: the short tap.
    Permission,
    /// A start lamp; `go` is the green one (higher and longer).
    Lights { go: bool },
    /// Crossing the line: a fanfare for a win, one note for everybody else.
    Finish { won: bool },
    /// A new record.
    Record,
}

/// Play a sound (subject to the account's sound setting and volume).
#[derive(Message, Clone, Copy, Debug, PartialEq)]
pub struct PlaySound(pub Sound);

/// The car you are driving, as a sound: `Some` while you drive, `None` = silent.
#[derive(Resource, Default, Clone, Copy, Debug, PartialEq)]
pub struct EngineNote(pub Option<Engine>);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Engine {
    /// Speed over top speed, 0..=1.
    pub rev: f32,
    pub sliding: bool,
}

/// One synthesised note: when (seconds from now), how long, how loud, what shape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Note {
    pub freq: f32,
    pub start: f64,
    pub dur: f64,
    pub vol: f32,
    pub wave: Wave,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wave {
    Sine,
    Square,
    Triangle,
}

const fn n(freq: f32, start: f64, dur: f64, vol: f32, wave: Wave) -> Note {
    Note {
        freq,
        start,
        dur,
        vol,
        wave,
    }
}

/// The notes of a one-shot, verbatim from `sound.ts` and `raceSound.ts`.
pub fn notes(s: Sound) -> Vec<Note> {
    use Wave::*;
    match s {
        Sound::Done => vec![n(659.25, 0.0, 0.18, 0.14, Sine), n(1318.51, 0.10, 0.18, 0.14, Sine)],
        Sound::Permission => vec![n(880.0, 0.0, 0.15, 0.12, Sine), n(659.25, 0.12, 0.15, 0.12, Sine)],
        Sound::Lights { go: true } => vec![n(1046.5, 0.0, 0.5, 0.16, Square)],
        Sound::Lights { go: false } => vec![n(523.25, 0.0, 0.16, 0.12, Square)],
        Sound::Finish { won: true } => vec![
            n(659.25, 0.0, 0.14, 0.14, Square),
            n(830.61, 0.13, 0.14, 0.14, Square),
            n(987.77, 0.26, 0.3, 0.16, Square),
        ],
        Sound::Finish { won: false } => vec![n(587.33, 0.0, 0.22, 0.11, Square)],
        Sound::Record => vec![
            n(880.0, 0.0, 0.1, 0.12, Triangle),
            n(1318.51, 0.1, 0.22, 0.13, Triangle),
        ],
    }
}

/// The master volume a sound plays at: 0 when sound is off.
pub fn master_volume(s: &ViewerSettings) -> f32 {
    if s.sound_on { s.volume.clamp(0.0, 1.0) } else { 0.0 }
}

pub(crate) struct SoundPlugin;

impl Plugin for SoundPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<PlaySound>()
            .init_resource::<EngineNote>()
            .add_systems(Last, (play, engine));
    }
}

#[cfg(target_arch = "wasm32")]
fn play(mut rx: MessageReader<PlaySound>, settings: Res<ViewerSettings>) {
    let vol = master_volume(&settings);
    for PlaySound(s) in rx.read() {
        if vol > 0.0 {
            web::play(&notes(*s), vol);
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn engine(note: Res<EngineNote>, settings: Res<ViewerSettings>) {
    let vol = master_volume(&settings);
    web::engine(note.0.filter(|_| vol > 0.0), vol);
}

/// The desktop: the account's gate and volume go into the shared engine, which then plays.
#[cfg(not(target_arch = "wasm32"))]
fn play(
    mut rx: MessageReader<PlaySound>,
    settings: Res<ViewerSettings>,
    audio: Option<Res<crate::audio::AudioEngineRes>>,
) {
    let Some(audio) = audio else {
        rx.clear();
        return;
    };
    let snd = audio.handle.sound();
    if settings.is_changed() || audio.is_added() {
        snd.set_enabled(settings.sound_on);
        snd.set_volume(settings.volume);
    }
    for PlaySound(s) in rx.read() {
        match *s {
            Sound::Done => snd.play_done(),
            Sound::Permission => snd.play_permission(),
            Sound::Lights { go } => snd.lights_beep(go),
            Sound::Finish { won } => snd.finish_chime(won),
            Sound::Record => snd.record_chime(),
        };
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn engine(note: Res<EngineNote>, settings: Res<ViewerSettings>, audio: Option<Res<crate::audio::AudioEngineRes>>) {
    let Some(audio) = audio else { return };
    let race = audio.handle.sound().race();
    match note.0.filter(|_| settings.sound_on) {
        // `update` takes px/s against a top speed; the note carries the ratio already.
        Some(e) => race.update(e.rev.clamp(0.0, 1.0), 1.0, e.sliding),
        None => {
            if race.running() {
                race.silence();
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod web {
    use super::{Engine, Note, Wave};
    use std::cell::RefCell;

    const ENGINE_VOL: f32 = 0.05;
    const SKID_VOL: f32 = 0.05;
    const IDLE_HZ: f32 = 58.0;
    const FLAT_HZ: f32 = 190.0;

    struct EngineGraph {
        osc: web_sys::OscillatorNode,
        sub: web_sys::OscillatorNode,
        noise: web_sys::AudioBufferSourceNode,
        gain: web_sys::GainNode,
        skid: web_sys::GainNode,
    }

    thread_local! {
        static CTX: RefCell<Option<web_sys::AudioContext>> = const { RefCell::new(None) };
        static ENGINE: RefCell<Option<EngineGraph>> = const { RefCell::new(None) };
    }

    fn with_ctx<R>(f: impl FnOnce(&web_sys::AudioContext) -> R) -> Option<R> {
        CTX.with(|cell| {
            let mut slot = cell.borrow_mut();
            if slot.is_none() {
                *slot = web_sys::AudioContext::new().ok();
            }
            let ac = slot.as_ref()?;
            if ac.state() == web_sys::AudioContextState::Suspended {
                let _ = ac.resume();
            }
            Some(f(ac))
        })
    }

    fn wave(w: Wave) -> web_sys::OscillatorType {
        match w {
            Wave::Sine => web_sys::OscillatorType::Sine,
            Wave::Square => web_sys::OscillatorType::Square,
            Wave::Triangle => web_sys::OscillatorType::Triangle,
        }
    }

    pub fn play(notes: &[Note], vol: f32) {
        with_ctx(|ac| {
            let t0 = ac.current_time();
            for n in notes {
                let peak = n.vol * vol;
                if peak <= 0.0 {
                    continue;
                }
                let (Ok(osc), Ok(gain)) = (ac.create_oscillator(), ac.create_gain()) else {
                    continue;
                };
                let t = t0 + n.start;
                osc.set_type(wave(n.wave));
                let _ = osc.frequency().set_value_at_time(n.freq, t);
                let g = gain.gain();
                let _ = g.set_value_at_time(peak, t);
                let _ = g.exponential_ramp_to_value_at_time(0.001, t + n.dur);
                let _ = osc.connect_with_audio_node(&gain);
                let _ = gain.connect_with_audio_node(&ac.destination());
                let _ = osc.start_with_when(t);
                let _ = osc.stop_with_when(t + n.dur);
            }
        });
    }

    fn start(ac: &web_sys::AudioContext) -> Option<EngineGraph> {
        let gain = ac.create_gain().ok()?;
        gain.gain().set_value(0.0);
        gain.connect_with_audio_node(&ac.destination()).ok()?;
        // A sawtooth alone is a wasp; a square an octave down under it is what makes it an engine.
        let osc = ac.create_oscillator().ok()?;
        osc.set_type(web_sys::OscillatorType::Sawtooth);
        osc.frequency().set_value(IDLE_HZ);
        let sub = ac.create_oscillator().ok()?;
        sub.set_type(web_sys::OscillatorType::Square);
        sub.frequency().set_value(IDLE_HZ / 2.0);
        let sub_gain = ac.create_gain().ok()?;
        sub_gain.gain().set_value(0.5);
        osc.connect_with_audio_node(&gain).ok()?;
        sub.connect_with_audio_node(&sub_gain).ok()?;
        sub_gain.connect_with_audio_node(&gain).ok()?;
        osc.start().ok()?;
        sub.start().ok()?;
        // Tyres: white noise through a band-pass, silent until something slides.
        let rate = ac.sample_rate();
        let buffer = ac.create_buffer(1, rate as u32, rate).ok()?;
        let mut data = vec![0f32; rate as usize];
        let mut seed: u32 = 0x9e37_79b9;
        for d in &mut data {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            *d = (seed as f32 / u32::MAX as f32) * 2.0 - 1.0;
        }
        buffer.copy_to_channel(&data, 0).ok()?;
        let noise = ac.create_buffer_source().ok()?;
        noise.set_buffer(Some(&buffer));
        noise.set_loop(true);
        let band = ac.create_biquad_filter().ok()?;
        band.set_type(web_sys::BiquadFilterType::Bandpass);
        band.frequency().set_value(1400.0);
        band.q().set_value(0.8);
        let skid = ac.create_gain().ok()?;
        skid.gain().set_value(0.0);
        noise.connect_with_audio_node(&band).ok()?;
        band.connect_with_audio_node(&skid).ok()?;
        skid.connect_with_audio_node(&ac.destination()).ok()?;
        noise.start().ok()?;
        Some(EngineGraph {
            osc,
            sub,
            noise,
            gain,
            skid,
        })
    }

    fn stop(g: EngineGraph) {
        #[allow(deprecated)]
        {
            let _ = g.osc.stop();
            let _ = g.sub.stop();
            let _ = g.noise.stop();
        }
        let _ = g.osc.disconnect();
        let _ = g.sub.disconnect();
        let _ = g.noise.disconnect();
        let _ = g.gain.disconnect();
        let _ = g.skid.disconnect();
    }

    /// Follow the car, ramped (a frequency that jumps every patch is a machine gun); `None` stops.
    pub fn engine(want: Option<Engine>, vol: f32) {
        ENGINE.with(|cell| {
            let mut slot = cell.borrow_mut();
            let Some(e) = want else {
                if let Some(g) = slot.take() {
                    stop(g);
                }
                return;
            };
            with_ctx(|ac| {
                if slot.is_none() {
                    *slot = start(ac);
                }
                let Some(g) = slot.as_ref() else { return };
                let t = ac.current_time();
                let rev = e.rev.clamp(0.0, 1.0);
                let hz = IDLE_HZ + (FLAT_HZ - IDLE_HZ) * rev;
                let _ = g.osc.frequency().linear_ramp_to_value_at_time(hz, t + 0.06);
                let _ = g.sub.frequency().linear_ramp_to_value_at_time(hz / 2.0, t + 0.06);
                // Quieter at a standstill, so a car waiting on the grid does not drone.
                let _ = g
                    .gain
                    .gain()
                    .linear_ramp_to_value_at_time(ENGINE_VOL * vol * (0.45 + 0.55 * rev), t + 0.06);
                let skid = if e.sliding { SKID_VOL * vol } else { 0.0 };
                let _ = g.skid.gain().linear_ramp_to_value_at_time(skid, t + 0.05);
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_are_the_typescript_ones() {
        assert_eq!(notes(Sound::Done).len(), 2);
        assert_eq!(notes(Sound::Done)[1].start, 0.10);
        assert_eq!(notes(Sound::Lights { go: true })[0].freq, 1046.5);
        assert_eq!(notes(Sound::Finish { won: true }).len(), 3);
    }

    #[test]
    fn the_gate_is_the_account_setting() {
        let mut s = ViewerSettings {
            volume: 0.5,
            ..Default::default()
        };
        assert_eq!(master_volume(&s), 0.5);
        s.sound_on = false;
        assert_eq!(master_volume(&s), 0.0);
    }
}
