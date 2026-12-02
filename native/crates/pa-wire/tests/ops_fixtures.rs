//! wire.md §8.3: the operations the server's tree does not emit today (array REVERSE, inserts and
//! moves, TYPE_ID subtypes, map CLEAR, DELETE_AND_ADD, a replaced collection or ref field) decode
//! to what the JS Decoder produces, from bytes the real encoder wrote
//! (`native/oracle/pa-wire/gen-ops.mts`).
#![allow(missing_docs)]

mod common;

use common::*;
use pa_wire::{SchemaDecoder, StateEvent};
use serde_json::Value;

fn fixture() -> Value {
    load_json(&local_fixtures().join("ops.json"))
}

fn label(e: &StateEvent) -> Option<(String, String, String)> {
    let (c, k, n) = match e {
        StateEvent::Added(c, k) => (c, k, "onAdd"),
        StateEvent::Changed(c, k, _) => (c, k, "onChange"),
        StateEvent::Removed(c, k) => (c, k, "onRemove"),
        _ => return None,
    };
    Some((c.wire_name().to_owned(), n.to_owned(), k.clone()))
}

/// The JS entry of a subclass carries fields this build does not read; keep the ones it does.
fn restrict(expected: &mut Value, known: &[String]) {
    if let Some(Value::Object(chars)) = expected.get_mut("characters") {
        for e in chars.values_mut() {
            if let Value::Object(m) = e {
                m.retain(|k, _| known.contains(k));
            }
        }
    }
}

#[test]
fn wire_06_wire_07_ops_match_the_js_decoder_step_by_step() {
    let fx = fixture();
    let hs = b64(fx["handshakeB64"].as_str().unwrap());
    let known: Vec<String> = fx["knownCharacterFields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    let mut dec = SchemaDecoder::from_handshake(&hs).expect("handshake with a subclass");
    dec.apply_full(&b64(fx["firstFullB64"].as_str().unwrap()))
        .unwrap();
    let steps = fx["steps"].as_array().unwrap();
    assert!(steps.len() >= 30);
    for step in steps {
        let name = step["name"].as_str().unwrap();
        let events = dec
            .apply_patch(&b64(step["patchB64"].as_str().unwrap()))
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let mut want = normalize(&step["decodedAfterPatch"]);
        restrict(&mut want, &known);
        normalise_dirs(&mut want);
        json_eq(&dec.state().to_json(), &want, 0.0, "state")
            .unwrap_or_else(|e| panic!("{name}: {e}"));

        let want_events: Vec<(String, String, String)> = step["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| {
                (
                    e["map"].as_str().unwrap().to_owned(),
                    e["event"].as_str().unwrap().to_owned(),
                    e["key"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        let got: Vec<_> = events.iter().filter_map(label).collect();
        if name.starts_with("collection field replaced") {
            // The JS callbacks lose the removals and the adds of a collection field that is
            // replaced as a whole (its callbacks are registered on the old map; the removal is
            // delivered as an `onChange` of the entry): DEV-WIRE-1. The server never does this.
            // The state matched above; the events say what happened.
            assert_eq!(
                got,
                [
                    (
                        "pets".to_owned(),
                        "onRemove".to_owned(),
                        "1000009".to_owned()
                    ),
                    ("pets".to_owned(), "onAdd".to_owned(), "1000020".to_owned()),
                    (
                        "pets".to_owned(),
                        "onChange".to_owned(),
                        "1000020".to_owned()
                    ),
                ],
                "{name}: events"
            );
        } else {
            assert_eq!(got, want_events, "{name}: events");
        }

        // A decoder given only this step's full state ends in the same state.
        let mut fresh = SchemaDecoder::from_handshake(&hs).unwrap();
        fresh
            .apply_full(&b64(step["fullB64"].as_str().unwrap()))
            .unwrap();
        json_eq(&fresh.state().to_json(), &want, 0.0, "fresh")
            .unwrap_or_else(|e| panic!("{name} (full): {e}"));
    }
    assert_eq!(dec.dropped_frames(), 0);
    let reports = dec.take_reports();
    assert!(reports.is_empty(), "{reports:?}");
}

#[test]
fn a_second_full_state_resyncs_and_says_what_changed() {
    let fx = fixture();
    let hs = b64(fx["handshakeB64"].as_str().unwrap());
    let steps = fx["steps"].as_array().unwrap();
    let mut dec = SchemaDecoder::from_handshake(&hs).unwrap();
    dec.apply_full(&b64(steps[14]["fullB64"].as_str().unwrap()))
        .unwrap();
    let before = dec.state().clone();
    // Same state again: nothing differs.
    assert!(
        dec.apply_full(&b64(steps[14]["fullB64"].as_str().unwrap()))
            .unwrap()
            .is_empty()
    );
    assert_eq!(dec.state(), &before);
    // A later full state: the events add up to the difference, and patches keep working after.
    let later = dec
        .apply_full(&b64(steps[24]["fullB64"].as_str().unwrap()))
        .unwrap();
    assert!(!later.is_empty());
    let mut fresh = SchemaDecoder::from_handshake(&hs).unwrap();
    fresh
        .apply_full(&b64(steps[24]["fullB64"].as_str().unwrap()))
        .unwrap();
    assert_eq!(dec.state(), fresh.state());
    let next = dec
        .apply_patch(&b64(steps[25]["patchB64"].as_str().unwrap()))
        .unwrap();
    fresh
        .apply_patch(&b64(steps[25]["patchB64"].as_str().unwrap()))
        .unwrap();
    assert!(!next.is_empty());
    assert_eq!(dec.state(), fresh.state());
}
