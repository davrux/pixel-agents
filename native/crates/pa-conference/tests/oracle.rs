//! The recorded behaviour of the TypeScript client (`tools/oracle.mts` drives the real
//! `LiveKitConference`, `videoFilters.ts` and livekit-client's `publishUtils`), replayed here:
//! CONFERENCE-40, 50, 60..65, 70, 71, 90, 91, 130.

use pa_conference::dispatch::{Incoming, handle_data};
use pa_conference::filter::{BgFilter, saved_filter};
use pa_conference::options::{camera_encodings, screen_encodings};
use pa_conference::packet::DataPacket;
use pa_conference::throttle::ReactionThrottle;
use pa_conference::volume::{clamp01, effective_volume, initials};
use serde_json::Value;

const NOW: u64 = 1_700_000_000_000;

fn fixture() -> Value {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/oracle.json");
    serde_json::from_slice(&std::fs::read(path).expect("fixture (run tools/fixtures.sh)"))
        .expect("fixture json")
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The events the TypeScript produced for one packet, in the shape of [`Incoming`].
fn expected_events(events: &[Value]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| {
            let e = e.as_array().unwrap();
            match e[0].as_str().unwrap() {
                "chat" => {
                    let m = &e[1];
                    Some(format!(
                        "chat|{}|{}|{}",
                        m["from"].as_str().unwrap(),
                        m["text"].as_str().unwrap(),
                        m["at"].as_f64().unwrap()
                    ))
                }
                "reaction" => Some(format!(
                    "reaction|{}|{}",
                    e[1].as_str().unwrap(),
                    e[2].as_str().unwrap()
                )),
                "notice" => Some(format!("notice|{}", e[1].as_str().unwrap())),
                _ => None, // state callbacks follow from the notice
            }
        })
        .collect()
}

#[test]
fn conference_60_to_65_onsdata_matches_the_original_on_every_recorded_packet() {
    let fx = fixture();
    let mut n = 0;
    for case in fx["decode"].as_array().unwrap() {
        let label = case["label"].as_str().unwrap();
        let bytes = unhex(case["bytes"].as_str().unwrap());
        let sender = case["sender"].as_object().map(|s| {
            (
                s["name"].as_str().unwrap().to_owned(),
                s["identity"].as_str().unwrap().to_owned(),
            )
        });
        let mut throttle = ReactionThrottle::new();
        let got = handle_data(
            &bytes,
            sender.as_ref().map(|(n, i)| (n.as_str(), i.as_str())),
            "me",
            NOW,
            &mut throttle,
        );
        let got: Vec<String> = match got {
            Some(Incoming::Chat { from, text, at, .. }) => vec![format!("chat|{from}|{text}|{at}")],
            Some(Incoming::Reaction { from, r, .. }) => vec![format!("reaction|{r}|{from}")],
            Some(Incoming::MuteMe { by }) => vec![format!(
                "notice|{by} muted you. Press \u{1f399} Mic to unmute."
            )],
            None => vec![],
        };
        let want = expected_events(case["events"].as_array().unwrap());
        // The chat line of the 100 kB case is compared by length and ends, the rest in full.
        assert_eq!(got, want, "{label}");
        n += 1;
    }
    assert!(n >= 49, "{n} cases replayed");
}

#[test]
fn conference_60_62_64_the_encoded_bytes_are_the_senders_bytes() {
    let fx = fixture();
    for case in fx["encode"].as_array().unwrap() {
        let published = case["published"].as_array().unwrap();
        let (packet, want) = match case["kind"].as_str().unwrap() {
            "chat" => {
                // `send_chat` ignores empty text, as `sendChat` does.
                let text = case["text"].as_str().unwrap();
                (
                    (!text.is_empty()).then(|| DataPacket::Chat {
                        text: text.to_owned(),
                        at: Some(case["at"].as_f64().unwrap()),
                    }),
                    published.first(),
                )
            }
            "react" => {
                let id = case["id"].as_str().unwrap();
                (
                    pa_conference::packet::is_reaction(id)
                        .then(|| DataPacket::Reaction { r: id.to_owned() }),
                    published.first(),
                )
            }
            "mute" => {
                let t = case["target"].as_str().unwrap();
                (
                    (t != "me").then(|| DataPacket::Mute {
                        target: t.to_owned(),
                    }),
                    published.first(),
                )
            }
            k => panic!("{k}"),
        };
        match (packet, want) {
            (Some(p), Some(w)) => {
                assert_eq!(hex(&p.encode()), w["bytes"].as_str().unwrap(), "{case}");
                if case["kind"] == "mute" {
                    assert_eq!(
                        w["opts"]["destinationIdentities"][0], case["target"],
                        "mute goes to the target only"
                    );
                } else {
                    assert!(
                        w["opts"].get("destinationIdentities").is_none(),
                        "broadcast"
                    );
                }
                assert_eq!(w["opts"]["reliable"], true);
            }
            (None, None) => {}
            (p, w) => panic!("sender disagrees for {case}: ours {p:?}, theirs {w:?}"),
        }
    }
}

#[test]
fn conference_62_the_reaction_gap_replays() {
    let fx = fixture();
    for case in fx["gap"].as_array().unwrap() {
        let label = case["label"].as_str().unwrap();
        let mut t = ReactionThrottle::new();
        let got: Vec<bool> = case["seq"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| {
                let (who, at) = (s[0].as_str().unwrap(), s[1].as_u64().unwrap());
                let id = if who == "send" || who == "recv-own" {
                    "me"
                } else {
                    who
                };
                t.allow(id, at)
            })
            .collect();
        let want: Vec<bool> = case["accepted"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b.as_bool().unwrap())
            .collect();
        assert_eq!(got, want, "{label}");
    }
}

#[test]
fn conference_70_effective_volume_and_clamp_replay() {
    let fx = fixture();
    for c in fx["volume"].as_array().unwrap() {
        let master = c["master"].as_f64().unwrap() as f32;
        let vol = c["vol"].as_f64().map_or(1.0, |v| v as f32);
        let got = effective_volume(vol, master, c["muted"].as_bool().unwrap());
        assert!(
            (f64::from(got) - c["out"].as_f64().unwrap()).abs() < 1e-6,
            "{c}: {got}"
        );
    }
    for c in fx["clamp"].as_array().unwrap() {
        let input = match c["in"].as_str().unwrap() {
            "NaN" => f32::NAN,
            "Infinity" => f32::INFINITY,
            "-Infinity" => f32::NEG_INFINITY,
            s => s.parse().unwrap(),
        };
        assert!(
            (f64::from(clamp01(input)) - c["out"].as_f64().unwrap()).abs() < 1e-6,
            "{c}"
        );
    }
}

#[test]
fn conference_50_initials_replay() {
    let fx = fixture();
    for c in fx["initials"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        // The tile asks `initials(local ? 'You' : name || identity)`.
        let arg = match name {
            "<local>" => "You",
            "" => "idX",
            n => n,
        };
        assert_eq!(initials(arg), c["out"].as_str().unwrap(), "{name:?}");
    }
}

#[test]
fn conference_90_91_filter_presets_and_saved_choice_replay() {
    let fx = fixture();
    for c in fx["filters"].as_array().unwrap() {
        let got = saved_filter(c["stored"].as_str(), c["image"].as_bool().unwrap());
        assert_eq!(got.id(), c["out"].as_str().unwrap(), "{c}");
    }
    let presets = fx["presets"].as_array().unwrap();
    assert_eq!(presets.len(), BgFilter::ALL.len());
    for (f, p) in BgFilter::ALL.iter().zip(presets) {
        assert_eq!(f.id(), p["id"].as_str().unwrap());
        assert_eq!(f.label(), p["label"].as_str().unwrap());
        assert_eq!(f.icon(), p["icon"].as_str().unwrap());
        assert_eq!(f.blur_radius().map(f64::from), p["blurRadius"].as_f64());
    }
}

#[test]
fn conference_130_encodings_equal_livekit_clients() {
    let fx = fixture();
    for c in fx["encodings"].as_array().unwrap() {
        let (w, h) = (
            c["w"].as_u64().unwrap() as u32,
            c["h"].as_u64().unwrap() as u32,
        );
        let got = if c["source"] == "camera" {
            camera_encodings(w, h)
        } else {
            screen_encodings(w, h)
        };
        let want = c["out"].as_array().unwrap();
        assert_eq!(got.len(), want.len(), "{c}");
        for (g, w) in got.iter().zip(want) {
            assert_eq!(g.rid.to_string(), w["rid"].as_str().unwrap(), "{c}");
            assert!(
                (g.scale_down - w["scaleDown"].as_f64().unwrap()).abs() < 1e-9,
                "{c}: {g:?}"
            );
            assert_eq!(g.max_bitrate, w["maxBitrate"].as_u64().unwrap(), "{c}");
            assert!(
                (g.max_framerate - w["maxFramerate"].as_f64().unwrap()).abs() < 1e-9,
                "{c}"
            );
        }
    }
}
