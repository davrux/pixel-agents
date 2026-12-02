//! The pure ports against fixtures recorded from the TypeScript client and matrix-js-sdk 42.2
//! (`native/scripts/gen-matrix-fixtures.sh`): names, collation, avatars, previews, sniffing,
//! content validation, attachment decryption, media addresses.
#![allow(missing_docs)]

mod common;

use common::{expect_str, fixture};
use pa_matrix_model::attach::{self, EncryptedFile, MediaRoute, Thumb};
use pa_matrix_model::compat::{self, MemberEvent, MemberNames, RoomNameInput, avatar, collate};
use pa_matrix_model::text::{self, PreviewSource};
use serde_json::{Value, json};

fn hex(s: &str) -> Vec<u8> {
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

const OWN: &str = "@me:hs.test";

/// What `Room.calculateRoomName` reads, taken from one room of a recorded `/sync` body the way
/// matrix-js-sdk accumulates it: state events, then timeline state events, in order.
fn name_input(room: &Value, invite: bool) -> RoomNameInput {
    let events: Vec<&Value> = if invite {
        room["invite_state"]["events"]
            .as_array()
            .unwrap()
            .iter()
            .collect()
    } else {
        room["state"]["events"]
            .as_array()
            .unwrap()
            .iter()
            .chain(room["timeline"]["events"].as_array().unwrap().iter())
            .filter(|e| e.get("state_key").is_some())
            .collect()
    };
    let mut members: Vec<MemberEvent> = Vec::new();
    let mut i = RoomNameInput {
        own_user: OWN.into(),
        ..Default::default()
    };
    for e in events {
        let content = &e["content"];
        let key = e["state_key"].as_str().unwrap();
        match e["type"].as_str().unwrap() {
            "m.room.member" => {
                let m = MemberEvent {
                    user_id: key.to_owned(),
                    membership: content["membership"].as_str().unwrap_or("").to_owned(),
                    displayname: content["displayname"].as_str().map(str::to_owned),
                };
                if key == OWN {
                    i.own_membership = m.membership.clone();
                }
                match members.iter().position(|x| x.user_id == m.user_id) {
                    Some(p) => members[p] = m,
                    None => members.push(m),
                }
            }
            "m.room.name" => i.explicit_name = content["name"].as_str().map(str::to_owned),
            "m.room.canonical_alias" => {
                i.canonical_alias = content["alias"].as_str().map(str::to_owned)
            }
            "io.element.functional_members" => {
                i.functional = content["service_members"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default();
            }
            "m.room.third_party_invite" => i
                .third_party_invites
                .push(content["display_name"].as_str().map(str::to_owned)),
            _ => {}
        }
    }
    let summary = &room["summary"];
    if let Some(h) = summary.get("m.heroes").and_then(Value::as_array) {
        i.heroes = Some(
            h.iter()
                .filter_map(|x| x.as_str())
                .filter(|u| *u != OWN)
                .map(str::to_owned)
                .collect(),
        );
    }
    i.joined = summary
        .get("m.joined_member_count")
        .and_then(Value::as_u64)
        .map_or_else(
            || members.iter().filter(|m| m.membership == "join").count() as u32,
            |n| n as u32,
        );
    i.invited = summary
        .get("m.invited_member_count")
        .and_then(Value::as_u64)
        .map_or_else(
            || members.iter().filter(|m| m.membership == "invite").count() as u32,
            |n| n as u32,
        );
    i.members = members;
    i
}

#[test]
fn room_names_members_and_avatar_fallback_equal_the_js_sdk() {
    let f = fixture("rooms.json");
    let sync = &f["sync"]["rooms"];
    let mut checked = 0;
    for row in f["rooms"].as_array().unwrap() {
        let id = row["roomId"].as_str().unwrap();
        let (room, invite) = match (sync["join"].get(id), sync["invite"].get(id)) {
            (Some(r), _) => (r, false),
            (None, Some(r)) => (r, true),
            _ => panic!("{id} is in neither"),
        };
        let input = name_input(room, invite);
        let label = f["caseIds"].get(id).and_then(Value::as_str).unwrap_or(id);
        assert_eq!(
            compat::room_name(&input),
            row["name"].as_str().unwrap(),
            "room name of {label}"
        );
        // Member names.
        let names = MemberNames::new(&input.members);
        for (user, m) in f["members"][id].as_object().unwrap() {
            assert_eq!(
                names.get(user),
                m["name"].as_str(),
                "member {user} of {label}"
            );
            assert_eq!(
                names.is_disambiguated(user),
                m["disambiguate"].as_bool().unwrap(),
                "disambiguate {user} of {label}"
            );
        }
        // Avatar fallback member.
        assert_eq!(
            compat::avatar_fallback_member(&input).as_deref(),
            f["avatarFallback"][id].as_str(),
            "avatar fallback of {label}"
        );
        checked += 1;
    }
    assert!(checked >= 200, "only {checked} rooms checked");
}

#[test]
fn collation_equals_intl_collator() {
    let f = fixture("pure.json");
    let c = &f["collator"];
    let mut sorted: Vec<String> = c["sorted"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    let expected = sorted.clone();
    sorted.reverse();
    sorted.sort_by(|a, b| collate::compare(a, b));
    assert_eq!(sorted, expected);
    for p in c["pairs"].as_array().unwrap() {
        let (a, b) = (p["a"].as_str().unwrap(), p["b"].as_str().unwrap());
        assert_eq!(
            collate::compare(a, b) as i32,
            p["cmp"].as_i64().unwrap() as i32,
            "{a:?} vs {b:?}"
        );
    }
    for p in c["localeCompare"].as_array().unwrap() {
        let (a, b) = (p["a"].as_str().unwrap(), p["b"].as_str().unwrap());
        assert_eq!(
            collate::locale_compare(a, b) as i32,
            p["cmp"].as_i64().unwrap() as i32,
            "{a:?} vs {b:?}"
        );
    }
}

#[test]
fn avatar_tint_and_initials_equal_matrix_skin() {
    let f = fixture("pure.json");
    for t in f["tints"].as_array().unwrap() {
        assert_eq!(
            avatar::avatar_tint(t["seed"].as_str().unwrap()),
            t["tint"].as_str().unwrap()
        );
    }
    for t in f["initials"].as_array().unwrap() {
        assert_eq!(
            avatar::initials_of(t["label"].as_str().unwrap()),
            t["initials"].as_str().unwrap(),
            "{:?}",
            t["label"]
        );
    }
}

#[test]
fn preview_and_reply_fallback_equal_the_store() {
    let f = fixture("pure.json");
    for p in f["previews"].as_array().unwrap() {
        let content = json!({"msgtype": "m.text", "body": p["body"]});
        let got = text::preview_text(PreviewSource {
            redacted: false,
            undecryptable: false,
            content: &content,
        });
        assert_eq!(got, expect_str(p, "preview"), "preview of {:?}", p["body"]);
    }
    for s in f["stripReplyFallback"].as_array().unwrap() {
        assert_eq!(
            text::strip_reply_fallback(s["input"].as_str().unwrap()),
            s["output"].as_str().unwrap(),
            "{:?}",
            s["input"]
        );
    }
    // The special lines.
    let none = json!({});
    assert_eq!(
        text::preview_text(PreviewSource {
            redacted: true,
            undecryptable: false,
            content: &none
        }),
        "(message deleted)"
    );
    assert_eq!(
        text::preview_text(PreviewSource {
            redacted: false,
            undecryptable: true,
            content: &none
        }),
        "🔒 Encrypted message"
    );
}

#[test]
fn sniffing_equals_media_ts() {
    let f = fixture("pure.json");
    for s in f["sniff"].as_array().unwrap() {
        let bytes = hex(s["hex"].as_str().unwrap());
        let name = s["name"].as_str().unwrap();
        let got = attach::sniff_image(&bytes);
        match (&s["image"], got) {
            (Value::Null, None) => {}
            (v, Some(g)) => {
                assert_eq!(v["mimetype"].as_str(), Some(g.mimetype), "{name}");
                assert_eq!(v["w"].as_u64(), Some(u64::from(g.w)), "{name}");
                assert_eq!(v["h"].as_u64(), Some(u64::from(g.h)), "{name}");
            }
            (v, g) => panic!("{name}: expected {v}, got {g:?}"),
        }
        assert_eq!(
            attach::sniff_image_type(&bytes),
            s["type"].as_str(),
            "{name} type"
        );
        assert_eq!(
            attach::is_png(&bytes),
            s["isPng"].as_bool().unwrap(),
            "{name} png"
        );
    }
}

#[test]
fn file_names_and_declared_types_equal_media_ts() {
    let f = fixture("pure.json");
    for c in f["filenames"].as_array().unwrap() {
        let got = attach::sanitize_filename(c["name"].as_str().unwrap(), "file");
        // A name cut inside an emoji is cut before it (DEV-MXM-02).
        assert_eq!(got, expect_str(c, "body"), "name {:?}", c["name"]);
    }
    for c in f["declaredTypes"].as_array().unwrap() {
        assert_eq!(
            attach::declared_type(c["type"].as_str().unwrap()),
            c["mimetype"].as_str().unwrap(),
            "{:?}",
            c["type"]
        );
    }
    for p in f["pictures"].as_array().unwrap() {
        let bytes = hex(p["bytesHex"].as_str().unwrap());
        let s = attach::sniff_image(&bytes).unwrap();
        let name = attach::sanitize_filename(
            p["name"].as_str().unwrap(),
            attach::default_picture_name(s.mimetype),
        );
        assert_eq!(name, p["content"]["body"].as_str().unwrap());
        assert_eq!(
            s.mimetype,
            p["content"]["info"]["mimetype"].as_str().unwrap()
        );
        assert_eq!(u64::from(s.w), p["content"]["info"]["w"].as_u64().unwrap());
        assert_eq!(u64::from(s.h), p["content"]["info"]["h"].as_u64().unwrap());
    }
    assert_eq!(
        f["uploadRefusals"]["file"],
        "That file is too big (limit 50 MB)."
    );
    assert_eq!(
        f["uploadRefusals"]["picture"],
        "That picture is too big (limit 16 MB)."
    );
    assert_eq!(
        f["uploadRefusals"]["notPicture"],
        "That file is not a PNG, JPEG or GIF."
    );
}

fn enc_json(f: &Option<EncryptedFile>) -> Value {
    f.as_ref().map_or(
        Value::Null,
        |f| json!({"url": f.url, "k": f.k, "iv": f.iv, "sha256": f.sha256, "v": f.v}),
    )
}

#[test]
fn content_narrowing_equals_media_ts() {
    let f = fixture("pure.json");
    for n in f["narrow"].as_array().unwrap() {
        let c = &n["content"];
        let img = attach::image_content_of(c);
        match (&n["image"], &img) {
            (Value::Null, None) => {}
            (v, Some(g)) => {
                assert_eq!(v["body"].as_str().unwrap(), g.body, "{c}");
                assert_eq!(v["info"]["mimetype"].as_str().unwrap(), g.mimetype, "{c}");
                assert_eq!(v["info"]["size"].as_f64().unwrap(), g.size, "{c}");
                assert_eq!(v["info"]["w"].as_f64(), g.w, "{c}");
                assert_eq!(v["info"]["h"].as_f64(), g.h, "{c}");
                assert_eq!(v["url"].as_str(), g.url.as_deref(), "{c}");
                match (v.get("file"), &g.file) {
                    (None | Some(Value::Null), None) => {}
                    (Some(u), None) if u.get("$undefined").is_some() => {}
                    (Some(vf), Some(gf)) => {
                        assert_eq!(vf["url"].as_str().unwrap(), gf.url);
                        assert_eq!(vf["key"]["k"].as_str().unwrap(), gf.k);
                        assert_eq!(vf["iv"].as_str().unwrap(), gf.iv);
                        assert_eq!(vf["hashes"]["sha256"].as_str().unwrap(), gf.sha256);
                        assert_eq!(vf["v"].as_str().unwrap(), gf.v);
                    }
                    other => panic!("file mismatch {other:?} for {c}; {}", enc_json(&g.file)),
                }
            }
            (v, g) => panic!("image: expected {v}, got {g:?} for {c}"),
        }
        let file = attach::file_content_of(c);
        match (&n["file"], &file) {
            (Value::Null, None) => {}
            (v, Some(g)) => {
                assert_eq!(v["msgtype"].as_str().unwrap(), g.msgtype, "{c}");
                assert_eq!(v["body"].as_str().unwrap(), g.body, "{c}");
                assert_eq!(v["info"]["mimetype"].as_str().unwrap(), g.mimetype, "{c}");
                assert_eq!(v["info"]["size"].as_f64().unwrap(), g.size, "{c}");
                assert_eq!(
                    n["playable"].as_bool(),
                    Some(attach::is_playable_video(g)),
                    "{c}"
                );
            }
            (v, g) => panic!("file: expected {v}, got {g:?} for {c}"),
        }
        let key = match (&img, &file) {
            (Some(i), _) => Some(attach::media_key_of(i.url.as_deref(), i.file.as_ref())),
            (None, Some(f)) => Some(attach::media_key_of(f.url.as_deref(), f.file.as_ref())),
            _ => None,
        };
        assert_eq!(key.as_deref(), n["key"].as_str(), "{c}");
    }
}

#[test]
fn attachment_decryption_equals_media_ts() {
    let f = fixture("pure.json");
    for d in f["decrypt"].as_array().unwrap() {
        let name = d["name"].as_str().unwrap();
        let file = &d["file"];
        let enc = EncryptedFile {
            url: file["url"].as_str().unwrap().to_owned(),
            k: file["key"]["k"].as_str().unwrap().to_owned(),
            iv: file["iv"].as_str().unwrap().to_owned(),
            sha256: file["hashes"]["sha256"].as_str().unwrap_or("").to_owned(),
            v: file["v"].as_str().unwrap().to_owned(),
        };
        let got = attach::decrypt_attachment(&hex(d["cipherHex"].as_str().unwrap()), &enc);
        match (d.get("ok"), d.get("error")) {
            (Some(ok), _) => assert_eq!(
                got.unwrap_or_else(|e| panic!("{name}: {e}")),
                hex(ok.as_str().unwrap()),
                "{name}"
            ),
            (_, Some(e)) => assert_eq!(got.unwrap_err().0, e.as_str().unwrap(), "{name}"),
            _ => unreachable!(),
        }
    }
}

#[test]
fn encryption_round_trips_and_has_the_wire_shape() {
    let plain: Vec<u8> = (0..1000u32).map(|i| (i * 7 + 3) as u8).collect();
    let enc = attach::encrypt_attachment(&plain).unwrap();
    assert_ne!(enc.ciphertext, plain);
    let mut file = enc.file.clone();
    file.url = "mxc://hs.test/x".into();
    assert_eq!(
        attach::decrypt_attachment(&enc.ciphertext, &file).unwrap(),
        plain
    );
    let j = file.to_json();
    assert_eq!(j["key"]["alg"], "A256CTR");
    assert_eq!(j["key"]["kty"], "oct");
    assert_eq!(j["key"]["ext"], true);
    assert_eq!(j["key"]["key_ops"], json!(["encrypt", "decrypt"]));
    assert_eq!(j["v"], "v2");
    // Unpadded standard base64 for iv and hash, unpadded url-safe for the key.
    assert!(!j["iv"].as_str().unwrap().contains('='));
    assert!(!j["hashes"]["sha256"].as_str().unwrap().contains('='));
    assert!(!j["key"]["k"].as_str().unwrap().contains(['+', '/', '=']));
    // The IV is 8 random bytes then 8 zero bytes: the counter starts at zero.
    use base64::Engine as _;
    let iv = base64::engine::general_purpose::STANDARD_NO_PAD
        .decode(file.iv)
        .unwrap();
    assert_eq!(&iv[8..], &[0u8; 8]);
    // Two encryptions of the same bytes differ (fresh key and IV).
    assert_ne!(
        attach::encrypt_attachment(&plain).unwrap().ciphertext,
        enc.ciphertext
    );
}

#[test]
fn mxc_resolution_equals_the_sdk() {
    let f = fixture("pure.json");
    for m in f["mxc"].as_array().unwrap() {
        let mxc = m["mxc"].as_str().unwrap();
        let exp = |k: &str| m[k].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
        let base = "https://hs.test";
        assert_eq!(
            attach::mxc_to_http(base, mxc, None, MediaRoute::Authenticated),
            exp("auth"),
            "{mxc}"
        );
        assert_eq!(
            attach::mxc_to_http(base, mxc, None, MediaRoute::Legacy),
            exp("legacy"),
            "{mxc}"
        );
        assert_eq!(
            attach::mxc_to_http(
                base,
                mxc,
                Some(Thumb {
                    width: 64.4,
                    height: 64.6
                }),
                MediaRoute::Authenticated
            ),
            exp("thumbAuth"),
            "{mxc}"
        );
        assert_eq!(
            attach::mxc_to_http(
                base,
                mxc,
                Some(Thumb {
                    width: 64.0,
                    height: 64.0
                }),
                MediaRoute::Legacy
            ),
            exp("thumbLegacy"),
            "{mxc}"
        );
    }
}
