//! SCENE-53, SCENE-65, CONFERENCE-67: every sound.ts / raceSound.ts program, rendered by the Rust
//! synth, against the buffers the real TypeScript produced in Chromium's OfflineAudioContext
//! (`native/oracle/pa-audio/gen.sh`, fixtures in `fixtures/synth`). The bound is -60 dB of error
//! energy relative to the signal's.

use pa_audio::synth::{self, Fidelity, Mulberry32, Note, Wave, race::RaceSound};
use serde_json::Value;
use std::path::PathBuf;

const RATE: f64 = 48_000.0;

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/synth")
}

fn load(name: &str) -> Vec<f32> {
    let bytes = std::fs::read(dir().join(format!("{name}.f32"))).unwrap();
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

fn notes_of(v: &Value) -> Vec<Note> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|n| Note {
            freq: n["freq"].as_f64().unwrap() as f32,
            start: n["start"].as_f64().unwrap(),
            dur: n["dur"].as_f64().unwrap(),
            vol: n["vol"].as_f64().unwrap() as f32,
            wave: Wave::parse(n["type"].as_str().unwrap_or("sine")).unwrap(),
        })
        .collect()
}

/// Error energy relative to signal energy, in dB, of `ours` against `reference` (`ours` padded
/// with silence: the browser renders a fixed window, we render as long as the sound is).
fn error_db(reference: &[f32], ours: &[f32]) -> f64 {
    let (mut sig, mut err) = (0f64, 0f64);
    for (i, r) in reference.iter().enumerate() {
        let o = ours.get(i).copied().unwrap_or(0.0);
        sig += f64::from(*r) * f64::from(*r);
        err += (f64::from(*r) - f64::from(o)).powi(2);
    }
    assert!(sig > 0.0, "silent reference");
    10.0 * (err / sig).log10()
}

fn render_engine(sc: &Value) -> Vec<f32> {
    let frames = sc["frames"].as_u64().unwrap() as usize;
    let volume = sc["alertVolume"].as_f64().unwrap() as f32;
    let mut eng = RaceSound::with_seed(Mulberry32::new(0x5eed_1234));
    eng.start();
    let mut updates: Vec<(usize, f32, f32, bool)> = sc["updates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| {
            (
                u["sample"].as_u64().unwrap() as usize,
                u["speed"].as_f64().unwrap() as f32,
                u["top"].as_f64().unwrap() as f32,
                u["sliding"].as_bool().unwrap(),
            )
        })
        .collect();
    updates.sort_by_key(|u| u.0);
    let stop = sc["stopSample"].as_u64().map(|s| s as usize);
    let mut out = vec![0f32; frames];
    // The browser's script runs at render-quantum boundaries; so does this loop.
    let mut pos = 0;
    let mut next_update = 0;
    while pos < frames {
        while next_update < updates.len() && updates[next_update].0 <= pos {
            let u = updates[next_update];
            eng.update(u.1, u.2, u.3, volume);
            next_update += 1;
        }
        if stop == Some(pos) {
            eng.stop();
        }
        let end = (pos + 128).min(frames);
        eng.render_add(&mut out[pos..end]);
        pos = end;
    }
    out
}

/// The notes a note-based scenario plays (`None` for the engine voice).
fn notes_for(sc: &Value) -> Option<Vec<Note>> {
    Some(match sc["kind"].as_str().unwrap() {
        "notes" => notes_of(&sc["notes"]),
        "program" => match sc["program"].as_str().unwrap() {
            "playDoneSound" => vec![
                Note::sine(659.25, 0.0, 0.18, 0.14),
                Note::sine(1318.51, 0.1, 0.18, 0.14),
            ],
            "playPermissionSound" => vec![
                Note::sine(880.0, 0.0, 0.15, 0.12),
                Note::sine(659.25, 0.12, 0.15, 0.12),
            ],
            p => panic!("{p}"),
        },
        "race" => match (sc["program"].as_str().unwrap(), sc["arg"].as_bool()) {
            ("lightsBeep", Some(true)) => vec![Note::new(1046.5, 0.0, 0.5, 0.16, Wave::Square)],
            ("lightsBeep", _) => vec![Note::new(523.25, 0.0, 0.16, 0.12, Wave::Square)],
            ("finishChime", Some(true)) => vec![
                Note::new(659.25, 0.0, 0.14, 0.14, Wave::Square),
                Note::new(830.61, 0.13, 0.14, 0.14, Wave::Square),
                Note::new(987.77, 0.26, 0.3, 0.16, Wave::Square),
            ],
            ("finishChime", _) => vec![Note::new(587.33, 0.0, 0.22, 0.11, Wave::Square)],
            ("recordChime", _) => vec![
                Note::new(880.0, 0.0, 0.1, 0.12, Wave::Triangle),
                Note::new(1318.51, 0.1, 0.22, 0.13, Wave::Triangle),
            ],
            (p, _) => panic!("{p}"),
        },
        _ => return None,
    })
}

/// Renders a scenario the way the oracle's Chromium did. `fidelity` only matters for note-based
/// programs; the engine voice has no onset artifact.
fn render(sc: &Value, fidelity: Fidelity) -> Vec<f32> {
    let vol = sc["alertVolume"].as_f64().unwrap_or(1.0) as f32;
    match notes_for(sc) {
        Some(notes) => synth::render_notes_with(&notes, vol, fidelity),
        None => render_engine(sc),
    }
}

/// The library's own programs, as the app calls them, against the same scenarios: they must be
/// the very notes the test table above spells out.
fn program(sc: &Value) -> Option<Vec<f32>> {
    let vol = sc["alertVolume"].as_f64().unwrap_or(1.0) as f32;
    match (sc["kind"].as_str()?, sc["program"].as_str()) {
        ("program", Some("playDoneSound")) => Some(synth::chime(vol)),
        ("program", Some("playPermissionSound")) => Some(synth::permission_chime(vol)),
        ("race", Some("lightsBeep")) => Some(synth::lights_beep(sc["arg"].as_bool()?, vol)),
        ("race", Some("finishChime")) => Some(synth::finish_chime(sc["arg"].as_bool()?, vol)),
        ("race", Some("recordChime")) => Some(synth::record_chime(vol)),
        _ => None,
    }
}

#[test]
fn scene_53_65_conference_67_every_program_matches_chromium_within_minus_60_db() {
    let index: Value =
        serde_json::from_slice(&std::fs::read(dir().join("index.json")).unwrap()).unwrap();
    assert_eq!(index["rate"].as_f64().unwrap(), RATE);
    let mut worst: Vec<(f64, String)> = Vec::new();
    for sc in index["scenarios"].as_array().unwrap() {
        let name = sc["name"].as_str().unwrap().to_string();
        let reference = load(&name);
        let ours = render(sc, Fidelity::ChromiumOnset);
        assert!(
            ours.len() <= reference.len() + 1,
            "{name}: we render {} samples, the window is {}",
            ours.len(),
            reference.len()
        );
        if let Ok(d) = std::env::var("PA_DUMP") {
            let bytes: Vec<u8> = ours.iter().flat_map(|v| v.to_le_bytes()).collect();
            std::fs::write(std::path::Path::new(&d).join(format!("{name}.f32")), bytes).unwrap();
        }
        worst.push((error_db(&reference, &ours), name.clone()));
        // The app's named programs are exactly the notes this test renders (clean fidelity).
        if let Some(p) = program(sc) {
            let clean = render(sc, Fidelity::Clean);
            assert_eq!(
                p, clean,
                "{name}: the library program differs from the scenario's notes"
            );
        }
    }
    worst.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
    for (db, name) in worst.iter().take(60) {
        println!("{db:8.1} dB  {name}");
    }
    let bad: Vec<_> = worst.iter().filter(|(db, _)| *db > -60.0).collect();
    assert!(bad.is_empty(), "above -60 dB: {bad:?}");
}

/// DEV-29: the app's notes sound at their own pitch from the first frame. The only difference from
/// Chromium's render is a note that starts part-way into a render quantum (its phase is offset by the
/// 440 Hz stretch Chromium plays first); every other note, and every frame before any such note
/// begins, is identical sample for sample.
#[test]
fn dev_29_clean_notes_differ_from_chromium_only_after_a_mid_quantum_onset() {
    let index: Value =
        serde_json::from_slice(&std::fs::read(dir().join("index.json")).unwrap()).unwrap();
    let mut checked = 0;
    let mut differing_notes = 0;
    for sc in index["scenarios"].as_array().unwrap() {
        let Some(notes) = notes_for(sc) else { continue };
        let name = sc["name"].as_str().unwrap();
        let compat = render(sc, Fidelity::ChromiumOnset);
        let clean = render(sc, Fidelity::Clean);
        assert_eq!(compat.len(), clean.len());
        // Frames covered by at least one note that does not start on a quantum boundary.
        let mut allowed = vec![false; compat.len()];
        for n in &notes {
            let start = (n.start * 48_000.0).ceil() as usize;
            if !start.is_multiple_of(128) {
                differing_notes += 1;
                let end = ((n.start + n.dur) * 48_000.0).round() as usize;
                for slot in &mut allowed[start..end.min(compat.len())] {
                    *slot = true;
                }
            }
        }
        for (f, (a, b)) in compat.iter().zip(&clean).enumerate() {
            if !allowed[f] {
                assert_eq!(
                    a, b,
                    "{name}: frame {f} differs outside a note that starts mid-quantum"
                );
            }
        }
        checked += 1;
    }
    assert!(checked > 40, "{checked}");
    assert!(
        differing_notes > 5,
        "the scenarios include notes that start mid-quantum ({differing_notes})"
    );
}

/// CONFERENCE-67: the production `REACTIONS` table, not a copy of it in this test, is what the
/// browser's `reactions.ts` says. The oracle's notes are read out of the TS source itself
/// (`gen-synth.mts`), so a value that drifts in the Rust table fails here, as does a jingle added
/// on one side only; and what the app plays for a reaction is what the oracle rendered.
#[test]
fn conference_67_the_reactions_table_is_reactions_ts() {
    let index: Value =
        serde_json::from_slice(&std::fs::read(dir().join("index.json")).unwrap()).unwrap();
    let scenarios: Vec<&Value> = index["scenarios"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["name"].as_str().unwrap().starts_with("reaction_"))
        .collect();
    assert_eq!(
        scenarios.len(),
        synth::REACTIONS.len(),
        "a reaction on one side only"
    );
    for (sc, r) in scenarios.iter().zip(synth::REACTIONS.iter()) {
        let name = sc["name"].as_str().unwrap();
        assert_eq!(name, format!("reaction_{}", r.id), "order and ids");
        let theirs = notes_of(&sc["notes"]);
        assert_eq!(theirs.len(), r.notes.len(), "{name}: note count");
        for (i, (t, o)) in theirs.iter().zip(r.notes).enumerate() {
            assert_eq!(t.wave, o.wave, "{name} note {i}: wave");
            for (what, a, b) in [
                ("freq", f64::from(t.freq), f64::from(o.freq)),
                ("start", t.start, o.start),
                ("dur", t.dur, o.dur),
                ("vol", f64::from(t.vol), f64::from(o.vol)),
            ] {
                assert!(
                    (a - b).abs() <= 1e-6 * a.abs().max(1.0),
                    "{name} note {i}: {what} is {b}, reactions.ts says {a}"
                );
            }
        }
        // What the app plays for the id, against the browser's render of the same table.
        let reference = load(name);
        let ours = synth::render_notes_with(r.notes, 1.0, Fidelity::ChromiumOnset);
        let db = error_db(&reference, &ours);
        assert!(db <= -60.0, "{name}: {db:.1} dB");
        let played = synth::reaction_jingle(r.id, 1.0).expect("a known id");
        assert_eq!(
            played,
            synth::render_notes_with(r.notes, 1.0, Fidelity::Clean),
            "{name}: reaction_jingle is the table rendered clean"
        );
    }
}
