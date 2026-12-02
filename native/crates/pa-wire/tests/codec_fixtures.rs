//! wire.md §8.1: the offline codec fixtures produced by the real `@colyseus/schema` 5.0.19
//! encoder and msgpackr 2.0.6 (`fixtures/wire-codec`), and the WIRE-49 name-binding variant
//! (`tests/fixtures/name-binding-variant.json`, `native/oracle/pa-wire/gen-name-binding.mts`).
#![allow(missing_docs)]

mod common;

use common::*;
use pa_wire::{Collection, Frame, MsgType, SchemaDecoder, ServerMsg, StateEvent};
use serde_json::{Value, json};

fn handshake() -> Vec<u8> {
    let h = load_json(&fixtures_dir().join("wire-codec/handshake.json"));
    b64(h["handshakeB64"].as_str().unwrap())
}

#[test]
fn wire_05_handshake_decodes_to_the_type_table_of_the_spec() {
    let h = load_json(&fixtures_dir().join("wire-codec/handshake.json"));
    assert_eq!(h["handshakeBytes"].as_u64(), Some(1901));
    let dec = SchemaDecoder::from_handshake(&handshake()).expect("handshake");
    let ours = dec.type_table_json();
    let theirs = h["typeTable"].as_array().unwrap();
    let ours = ours.as_array().unwrap();
    assert_eq!(ours.len(), theirs.len(), "type count");
    for t in theirs {
        let id = t["id"].as_u64().unwrap();
        let mine = ours
            .iter()
            .find(|o| o["id"].as_u64() == Some(id))
            .unwrap_or_else(|| panic!("type {id}"));
        let (mf, tf) = (
            mine["fields"].as_array().unwrap(),
            t["fields"].as_array().unwrap(),
        );
        assert_eq!(mf.len(), tf.len(), "type {id} field count");
        for (a, b) in mf.iter().zip(tf) {
            assert_eq!(a["index"], b["index"], "type {id}");
            assert_eq!(a["name"], b["name"], "type {id} index {}", a["index"]);
            let (a_ty, b_ty) = (a["type"].as_str().unwrap(), b["type"].as_str().unwrap());
            let ok = match b_ty {
                "" => a_ty.starts_with("ref:"),
                "map" | "array" => a_ty.starts_with(b_ty),
                prim => a_ty == prim,
            };
            assert!(ok, "type {id} field {}: {a_ty} vs {b_ty}", a["name"]);
        }
    }
    // The table of wire.md 3.9.2: ids and the first fields of each type.
    let by =
        |id: u64| ours.iter().find(|o| o["id"].as_u64() == Some(id)).unwrap()["fields"].clone();
    assert_eq!(by(0).as_array().unwrap().len(), 7);
    assert_eq!(by(0)[3]["name"], "race");
    assert_eq!(
        by(1).as_array().unwrap().len(),
        27,
        "CharacterSync inherits PawnSync"
    );
    assert_eq!(by(1)[26]["name"], "voiceChannel");
    assert_eq!(by(2).as_array().unwrap().len(), 6);
    assert_eq!(by(3)[12]["name"], "scufflePartnerId");
    assert_eq!(by(4)[24]["name"], "ownerId");
    assert_eq!(by(5)[15]["name"], "setupGadgets");
    assert_eq!(by(6)[3]["name"], "delays");
}

fn event_label(e: &StateEvent) -> Option<(String, &'static str, String)> {
    let (c, k, name) = match e {
        StateEvent::Added(c, k) => (c, k, "onAdd"),
        StateEvent::Changed(c, k, _) => (c, k, "onChange"),
        StateEvent::Removed(c, k) => (c, k, "onRemove"),
        _ => return None,
    };
    Some((c.wire_name().to_owned(), name, k.clone()))
}

#[test]
fn wire_06_wire_07_every_scripted_step_matches_the_js_decoder() {
    let seq = load_json(&fixtures_dir().join("wire-codec/sequence.json"));
    let steps = seq["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 85);
    let hs = handshake();
    let mut dec = SchemaDecoder::from_handshake(&hs).unwrap();
    // The JS decoder starts from the first encodeAll() of the empty state, which is the bytes
    // step 0 recorded as its full state.
    dec.apply_full(&b64(steps[0]["fullB64"].as_str().unwrap()))
        .expect("first full state");
    for step in steps {
        let name = step["name"].as_str().unwrap();
        let patch = b64(step["patchB64"].as_str().unwrap());
        let events = dec
            .apply_patch(&patch)
            .unwrap_or_else(|e| panic!("step {name}: {e:?}"));
        let mut expected = normalize(&step["decodedAfterPatch"]);
        normalise_dirs(&mut expected);
        json_eq(&dec.state().to_json(), &expected, 0.0, "state")
            .unwrap_or_else(|e| panic!("step {name}: {e}"));

        // The event stream (onAdd / onChange / onRemove of the four maps) in the JS order.
        let want: Vec<(String, String, String)> = step["events"]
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
        let got: Vec<(String, String, String)> = events
            .iter()
            .filter_map(event_label)
            .map(|(c, e, k)| (c, e.to_owned(), k))
            .collect();
        assert_eq!(got, want, "step {name}: events");

        // A decoder that was only ever given this step's full state agrees (fullStateDecodesToSame).
        let mut fresh = SchemaDecoder::from_handshake(&hs).unwrap();
        fresh
            .apply_full(&b64(step["fullB64"].as_str().unwrap()))
            .unwrap();
        json_eq(&fresh.state().to_json(), &expected, 0.0, "fresh")
            .unwrap_or_else(|e| panic!("step {name} (full): {e}"));
    }
    assert!(
        dec.take_reports()
            .iter()
            .all(|r| r.what == "state-mismatch"),
        "only the dir 255 step may report"
    );
    assert_eq!(dec.dropped_frames(), 0);
}

#[test]
fn wire_12_dir_outside_0_to_3_decodes_as_0_and_flags_once() {
    let seq = load_json(&fixtures_dir().join("wire-codec/sequence.json"));
    let steps = seq["steps"].as_array().unwrap();
    let mut dec = SchemaDecoder::from_handshake(&handshake()).unwrap();
    dec.apply_full(&b64(steps[0]["fullB64"].as_str().unwrap()))
        .unwrap();
    let mut flagged_at = None;
    for (i, step) in steps.iter().enumerate() {
        dec.apply_patch(&b64(step["patchB64"].as_str().unwrap()))
            .unwrap();
        if flagged_at.is_none() && dec.state_mismatch().is_some() {
            flagged_at = Some(i);
        }
    }
    // Step 66 sets dir = 255 (and step 3 set 3, which is valid).
    assert_eq!(flagged_at, Some(66));
    assert_eq!(dec.state_mismatch(), Some("character.dir = 255"));
    assert_eq!(dec.state().characters["1"].dir, 0);
    let reports = dec.take_reports();
    assert_eq!(
        reports
            .iter()
            .filter(|r| r.what == "state-mismatch")
            .count(),
        1
    );
    assert!(dec.take_reports().is_empty(), "reported once, then drained");
}

#[test]
fn wire_08_wire_47_wire_50_server_payloads_decode_to_the_js_values() {
    let p = load_json(&fixtures_dir().join("wire-codec/payloads.json"));
    for row in p["serverToClient"].as_array().unwrap() {
        let name = row["name"].as_str().unwrap();
        let bytes = b64(row["bytesB64"].as_str().unwrap());
        let v = pa_wire::unpack(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        let got = pa_wire::to_json(&v);
        let mut want = normalize(&row["unpacked"]);
        // NaN and Infinity cannot be JSON: both sides read them as null.
        if name == "special numbers" {
            want = json!([null, null, null, 0]);
        }
        json_eq(&got, &want, 0.0, name).unwrap_or_else(|e| panic!("{e}"));
        // Re-encoding with the msgpackr rules gives the bytes msgpackr wrote.
        if ![
            "special numbers",
            "undefined member",
            "zoneList entry with undefined members",
            "floats",
        ]
        .contains(&name)
        {
            assert_eq!(pa_wire::pack(&v), bytes, "{name}: re-encode");
        }
    }
}

#[test]
fn wire_50_integers_beyond_32_bits_arrive_as_float64_and_still_read_as_numbers() {
    let p = load_json(&fixtures_dir().join("wire-codec/payloads.json"));
    let row = p["serverToClient"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "ints outside [-2^31, 2^32-1] become float64")
        .unwrap();
    let v = pa_wire::unpack(&b64(row["bytesB64"].as_str().unwrap())).unwrap();
    let j = pa_wire::to_json(&v);
    assert_eq!(j[0].as_i64(), Some(4_294_967_296));
    assert_eq!(j[1].as_i64(), Some(-3_000_000_000));
    assert_eq!(
        j[2].as_i64(),
        Some(1_732_700_000_000),
        "an epoch-ms timestamp"
    );
    // A chat line with a float64 `at` decodes without loss, through the typed message.
    let chat = p["serverToClient"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "chat line")
        .unwrap();
    let v = pa_wire::unpack(&b64(chat["bytesB64"].as_str().unwrap())).unwrap();
    // The recorded chat line carries `at` as a 32-bit-safe int only if small; build the float form.
    let mut raw = vec![0x0D, 0xA1, b'm'];
    raw.extend(pa_wire::pack(&v));
    let Frame::RoomData { ty, payload } = Frame::parse(&raw).unwrap() else {
        panic!("not room data")
    };
    assert_eq!(ty, MsgType::Str("m".into()));
    match ServerMsg::decode(&ty, payload.as_ref()).unwrap() {
        ServerMsg::Chat(line) => {
            assert_eq!(line.from, "fixtureuser");
            assert_eq!(line.id, Some(3));
            assert_eq!(line.at, 1_732_700_000_000.0);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn wire_49_binds_by_name_when_the_server_inserts_and_removes_fields() {
    let fx = load_json(&local_fixtures().join("name-binding-variant.json"));
    let hs = b64(fx["handshakeB64"].as_str().unwrap());
    let mut dec = SchemaDecoder::from_handshake(&hs).expect("variant handshake");
    // The variant really is different from the real one: an extra field shifts the indices.
    let real = SchemaDecoder::from_handshake(&handshake()).unwrap();
    assert_ne!(dec.type_table_json(), real.type_table_json());

    dec.apply_full(&b64(fx["fullB64"].as_str().unwrap()))
        .unwrap();
    let known = |c: &Value| -> Value {
        // What this build reads of a character: the variant's JSON restricted to the known
        // names, zero values for the one the variant removed (`helmet`).
        let mut out = serde_json::Map::new();
        for f in fx["knownCharacterFields"].as_array().unwrap() {
            let f = f.as_str().unwrap();
            out.insert(
                f.to_owned(),
                c.get(f).cloned().unwrap_or_else(|| fx["zero"][f].clone()),
            );
        }
        Value::Object(out)
    };
    let check = |dec: &SchemaDecoder, expected: &Value, what: &str| {
        let got = dec.state().to_json();
        let chars = expected["characters"].as_object().unwrap();
        assert_eq!(
            got["characters"].as_object().unwrap().len(),
            chars.len(),
            "{what}: character count"
        );
        for (k, c) in chars {
            let mut want = known(c);
            normalise_dirs_one(&mut want);
            json_eq(
                &got["characters"][k],
                &want,
                0.0,
                &format!("{what}: character {k}"),
            )
            .unwrap();
        }
        for coll in ["pets", "karts", "tvScreens"] {
            let mut e = normalize(&expected[coll]);
            if coll != "tvScreens" {
                let mut holder = json!({ coll: e.clone() });
                normalise_dirs(&mut holder);
                e = holder[coll].clone();
            }
            json_eq(&got[coll], &e, 0.0, &format!("{what}: {coll}")).unwrap();
        }
        json_eq(
            &got["race"],
            &normalize(&expected["race"]),
            0.0,
            &format!("{what}: race"),
        )
        .unwrap();
    };
    check(&dec, &normalize(&fx["afterFull"]), "full");
    for (i, p) in fx["patches"].as_array().unwrap().iter().enumerate() {
        let events = dec
            .apply_patch(&b64(p["patchB64"].as_str().unwrap()))
            .unwrap();
        check(
            &dec,
            &normalize(&p["decodedAfterPatch"]),
            &format!("patch {i}"),
        );
        if p["expectEvent"].is_string() {
            assert!(!events.is_empty(), "patch {i} changed something");
        }
    }
    // The extra and the removed field are not errors.
    assert_eq!(dec.dropped_frames(), 0);
    // Character 3 carries dir = 9: that is the one thing worth a report.
    let reports = dec.take_reports();
    assert!(
        reports.iter().all(|r| r.what == "state-mismatch"),
        "{reports:?}"
    );
    assert_eq!(dec.state_mismatch(), Some("character.dir = 9"));
    // A change that only touches the field this build does not know still fires `Changed`, with
    // no field named (JS fires onChange for any change).
    let last = dec
        .apply_patch(&b64(fx["onlyUnknownFieldPatchB64"].as_str().unwrap()))
        .unwrap();
    let c = last
        .iter()
        .find(|e| matches!(e, StateEvent::Changed(Collection::Characters, ..)))
        .expect("Changed");
    assert!(matches!(c, StateEvent::Changed(_, _, f) if f.is_empty()));
}

fn normalise_dirs_one(v: &mut Value) {
    if let Some(d) = v.get("dir").and_then(Value::as_i64)
        && !(0..=3).contains(&d)
    {
        v["dir"] = Value::from(0);
    }
}
