//! Pure ports pinned against fixtures recorded from the TypeScript original
//! (`native/oracle/pa-matrix-session/gen.sh`). A test that claims a feature ID has it in its name.

use std::path::Path;

use pa_matrix_session::error::{
    ApiError, ErrorOrigin, Sink, Surface, describe_error, host_from_input, host_from_mxid, text_for,
};
use pa_matrix_session::format::{
    KeyImportResult, build_export_filename, describe_import_result, fmt_fingerprint, format_kb,
};
use pa_matrix_session::homeserver::{AddressError, normalise};
use pa_matrix_session::notify::{Attention, Candidate, InviteCandidate, Kind, Notifier, Prefs};
use pa_matrix_session::storage::{db_names, db_prefix, namespace_string, parse_nsgen};
use pa_matrix_session::texts;
use serde_json::Value;

fn fixture(name: &str) -> Value {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    serde_json::from_slice(&std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())))
        .unwrap()
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap()
}

#[test]
fn matrix_08_homeserver_address_matches_the_typescript() {
    let f = fixture("homeserver_url.json");
    let rows = f["rows"].as_array().unwrap();
    assert!(rows.len() >= 60);
    for r in rows {
        let input = s(&r["input"]);
        let out = &r["output"];
        let got = normalise(input);
        if out["ok"].as_bool().unwrap() {
            let hs = got.unwrap_or_else(|e| panic!("{input:?}: expected ok, got {e:?}"));
            assert_eq!(hs.base_url, s(&out["baseUrl"]), "{input:?}");
            assert_eq!(hs.origin, s(&out["origin"]), "{input:?}");
        } else {
            let e = got.expect_err(&format!("{input:?} must be refused"));
            let ts = s(&out["error"]);
            match e {
                AddressError::NotAnAddress => assert_eq!(ts, texts::BAD_ADDRESS, "{input:?}"),
                // The TypeScript says "this page is served over a secure connection"; the native
                // wording differs (DEV-MXS-02), the CLASS of refusal is what is pinned.
                AddressError::HttpsRequired => {
                    assert!(ts.starts_with("HTTPS is required"), "{input:?}")
                }
            }
        }
    }
}

fn api_error_of(make: &Value) -> ApiError {
    match s(&make["kind"]) {
        "matrix" => {
            let status = make["status"].as_u64().unwrap() as u16;
            let mut e = ApiError::http(status, s(&make["errcode"]), s(&make["message"]))
                .with_soft_logout(make["softLogout"].as_bool().unwrap());
            if status == 0 {
                e.origin = ErrorOrigin::Transport;
            }
            e
        }
        // Every non-SDK error is status 0 in the TypeScript.
        "plainError" | "notAnError" | "connection" => ApiError::transport("x"),
        "abort" => ApiError::transport("Aborted."),
        "sdk" => match make["httpStatus"].as_u64() {
            None => ApiError::transport("x"),
            Some(st) => {
                let data = &make["data"];
                let mut e = ApiError::http(
                    st as u16,
                    s(&make["errcode"]),
                    data["error"].as_str().unwrap_or(""),
                )
                .with_soft_logout(data["soft_logout"].as_bool().unwrap_or(false));
                e.retry_after_ms = data["retry_after_ms"].as_u64();
                e
            }
        },
        k => panic!("kind {k}"),
    }
}

#[test]
fn matrix_13_describe_error_matches_the_typescript_table() {
    let f = fixture("describe_error.json");
    let rows = f["rows"].as_array().unwrap();
    assert!(rows.len() >= 30);
    for r in rows {
        let e = api_error_of(&r["make"]);
        let host = s(&r["host"]);
        let want = s(&r["output"]);
        // One TS row is a matrix-js-sdk artefact ("MatrixError: [500] Unknown message" is the JS
        // library's own message for an error body with no text); native falls back to the
        // sentence of last resort (DEV-MXS-01).
        if want == "MatrixError: [500] Unknown message" {
            assert_eq!(describe_error(&e, host), texts::SOMETHING_WENT_WRONG);
            continue;
        }
        assert_eq!(describe_error(&e, host), want, "{}", r["make"]);
    }
}

#[test]
fn matrix_101_routing_is_decided_once_and_fixes_the_collapse() {
    let host = "hs.example";
    // The two sinks, as MATRIX-101 lists them.
    for s in [
        Surface::Login,
        Surface::InviteAnswer,
        Surface::EditSave,
        Surface::KeyExport,
        Surface::SetUpRecovery,
        Surface::BackupRestore,
    ] {
        assert_eq!(s.sink(), Sink::Described, "{s:?}");
    }
    for s in [
        Surface::TimelineMedia,
        Surface::UploadStatus,
        Surface::Clipboard,
        Surface::ThreadsList,
        Surface::UnlockOwn,
        Surface::TimelineLoad,
    ] {
        assert_eq!(s.sink(), Sink::Raw, "{s:?}");
    }
    // Raw: the message, no rewrite, even for a network error and an M_FORBIDDEN.
    let net = ApiError::transport("connection refused");
    assert_eq!(
        text_for(Surface::UploadStatus, &net, host),
        "connection refused"
    );
    let forb = ApiError::http(403, "M_FORBIDDEN", "You may not");
    assert_eq!(text_for(Surface::TimelineMedia, &forb, host), "You may not");
    // Described, a failed request: MATRIX-13 exactly.
    assert_eq!(
        text_for(Surface::EditSave, &net, host),
        texts::network_unreachable(host)
    );
    assert_eq!(
        text_for(
            Surface::Login,
            &ApiError::http(429, "M_LIMIT_EXCEEDED", "x"),
            host
        ),
        texts::TOO_MANY_ATTEMPTS
    );
    // The fix (DEV-MXS-01): a local error keeps its own words on a described surface...
    for local in [
        "Cancelled.",
        "That message is no longer loaded.",
        "Not signed in.",
    ] {
        let e = ApiError::local(local);
        for s in [
            Surface::EditSave,
            Surface::SetUpRecovery,
            Surface::KeyExport,
            Surface::ProfilePicture,
            Surface::Join,
        ] {
            assert_eq!(text_for(s, &e, host), local, "{s:?}");
        }
    }
    // ...and a refusal says "wrong password" only at login.
    assert_eq!(
        text_for(Surface::Login, &forb, host),
        texts::WRONG_CREDENTIALS
    );
    assert_eq!(text_for(Surface::Delete, &forb, host), "You may not");
    assert_eq!(
        text_for(
            Surface::Delete,
            &ApiError::http(403, "M_FORBIDDEN", ""),
            host
        ),
        texts::NOT_ALLOWED
    );
    // An empty raw message still says something.
    assert_eq!(
        text_for(Surface::UploadStatus, &ApiError::http(500, "", ""), host),
        texts::SOMETHING_WENT_WRONG
    );
}

#[test]
fn matrix_13_host_helpers_match_the_typescript() {
    let f = fixture("helpers.json");
    for r in f["hostFromInput"].as_array().unwrap() {
        assert_eq!(
            host_from_input(s(&r["input"])),
            s(&r["output"]),
            "hostFromInput {}",
            r["input"]
        );
    }
    for r in f["hostFromMxid"].as_array().unwrap() {
        assert_eq!(
            host_from_mxid(s(&r["input"])),
            s(&r["output"]),
            "hostFromMxid {}",
            r["input"]
        );
    }
}

#[test]
fn matrix_28_29_30_formatting_helpers_match_the_typescript() {
    let f = fixture("helpers.json");
    for r in f["formatKb"].as_array().unwrap() {
        assert_eq!(
            format_kb(r["input"].as_f64().unwrap()),
            s(&r["output"]),
            "formatKb {}",
            r["input"]
        );
    }
    for r in f["fmtFingerprint"].as_array().unwrap() {
        assert_eq!(fmt_fingerprint(s(&r["input"])), s(&r["output"]));
    }
    for r in f["buildExportFilename"].as_array().unwrap() {
        assert_eq!(
            build_export_filename(s(&r["input"]), s(&r["date"])),
            s(&r["output"]),
            "{}",
            r["input"]
        );
    }
    for r in f["describeImportResult"].as_array().unwrap() {
        let i = &r["input"];
        let got = describe_import_result(&KeyImportResult {
            imported: i["imported"].as_u64().unwrap() as u32,
            total: i["total"].as_u64().unwrap() as u32,
            failures: i["failures"].as_u64().unwrap() as u32,
            counted: i["counted"].as_bool().unwrap(),
        });
        assert_eq!(got, s(&r["output"]));
    }
}

#[test]
fn matrix_12_namespace_and_names_match_the_typescript() {
    let f = fixture("namespace.json");
    let rows = f["rows"].as_array().unwrap();
    assert!(rows.len() > 50);
    for r in rows {
        let nsgen = parse_nsgen(r["nsgen"].as_str());
        let ns = namespace_string(s(&r["pa"]), s(&r["origin"]), s(&r["mx"]), nsgen);
        assert_eq!(ns, s(&r["ns"]), "{r}");
        assert_eq!(db_prefix(&ns), s(&r["prefix"]));
        let names = db_names(&ns);
        assert_eq!(names[0], s(&r["names"][0]));
        assert_eq!(names[1], s(&r["names"][1]));
    }
}

fn candidate(c: &Value) -> Candidate {
    Candidate {
        event_id: s(&c["eventId"]).into(),
        room_id: s(&c["roomId"]).into(),
        room_name: s(&c["roomName"]).into(),
        is_dm: c["isDm"].as_bool().unwrap(),
        sender_name: s(&c["senderName"]).into(),
        push_notify: c["pushNotify"].as_bool().unwrap(),
        is_highlight: c["isHighlight"].as_bool().unwrap(),
        preview: s(&c["preview"]).into(),
        kind: match s(&c["kind"]) {
            "picture" => Kind::Picture,
            "file" => Kind::File,
            _ => Kind::Message,
        },
    }
}

#[test]
fn matrix_90_91_92_notification_scenarios_replay_the_typescript_class() {
    let f = fixture("notify.json");
    let scenarios = f["scenarios"].as_array().unwrap();
    assert!(scenarios.len() >= 40);
    for sc in scenarios {
        let name = s(&sc["name"]);
        let mut n = Notifier::new();
        let mut prefs = Prefs {
            enabled: true,
            show_body: false,
        };
        let mut att = Attention::default();
        let mut sent: Vec<(String, String)> = Vec::new();
        for (op, step) in sc["ops"]
            .as_array()
            .unwrap()
            .iter()
            .zip(sc["steps"].as_array().unwrap())
        {
            let before = sent.len();
            match s(&op["op"]) {
                "prefs" => {
                    prefs = Prefs {
                        enabled: op["enabled"].as_bool().unwrap(),
                        show_body: op["showBody"].as_bool().unwrap(),
                    }
                }
                "attention" => {
                    att = Attention {
                        panel_open: op["panelOpen"].as_bool().unwrap(),
                        app_focused: op["appFocused"].as_bool().unwrap(),
                        open_room_id: op["openRoomId"].as_str().map(str::to_owned),
                    }
                }
                "consider" => n.consider(&candidate(&op["c"]), prefs, &att),
                "invite" => {
                    let c = &op["c"];
                    let inv = InviteCandidate {
                        room_name: s(&c["roomName"]).into(),
                        inviter_name: s(&c["inviterName"]).into(),
                        is_dm: c["isDm"].as_bool().unwrap(),
                    };
                    if let Some(o) = n.invite(&inv, prefs, &att) {
                        sent.push((o.title, o.body));
                    }
                }
                "flush" | "tick" => {
                    // `tick` fires the scheduled flush only when a timer is armed.
                    if s(&op["op"]) == "flush" || n.wants_timer() {
                        sent.extend(n.flush(prefs).into_iter().map(|o| (o.title, o.body)));
                    }
                }
                "reset" => n.reset(),
                o => panic!("{o}"),
            }
            let want: Vec<(String, String)> = step["sent"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| (s(&p[0]).to_owned(), s(&p[1]).to_owned()))
                .collect();
            assert_eq!(&sent[before..], &want[..], "{name}: {op}");
            assert_eq!(
                n.wants_timer(),
                step["armed"].as_bool().unwrap(),
                "{name}: armed after {op}"
            );
        }
    }
}

#[test]
fn matrix_32_decryption_failure_words_match_the_typescript() {
    use pa_matrix_session::utd::{UtdAction, describe_code};
    let f = fixture("decrypt_errors.json");
    for r in f["rows"].as_array().unwrap() {
        let code = r["code"].as_str();
        let got = describe_code(code);
        let want = &r["out"];
        assert_eq!(got.text, s(&want["text"]), "{code:?}");
        assert_eq!(got.code, s(&want["code"]), "{code:?}");
        let action = match got.action {
            Some(UtdAction::Unlock) => Some("unlock"),
            Some(UtdAction::Verify) => Some("verify"),
            None => None,
        };
        assert_eq!(action, want["action"].as_str(), "{code:?}");
    }
}

#[test]
fn matrix_29_key_file_structure_is_classified_like_the_typescript() {
    use pa_matrix_session::keyfile::{KeyFileErrorKind, inspect};
    let f = fixture("keyfile.json");
    for d in f["decrypts"].as_array().unwrap() {
        let name = s(&d["name"]);
        let got = inspect(s(&d["text"]));
        match (d["ok"].as_bool().unwrap(), d["kind"].as_str()) {
            (false, Some("not-a-key-file")) => {
                assert_eq!(
                    got.unwrap_err().kind,
                    KeyFileErrorKind::NotAKeyFile,
                    "{name}"
                )
            }
            (false, Some("corrupt")) => {
                assert_eq!(got.unwrap_err().kind, KeyFileErrorKind::Corrupt, "{name}")
            }
            // Everything that gets past the structural checks is the HMAC's business, which the
            // matrix-sdk codec answers (see tests/keys.rs).
            _ => {
                got.unwrap_or_else(|e| panic!("{name}: structural check refused: {e:?}"));
            }
        }
    }
    for file in f["files"].as_array().unwrap() {
        let i = inspect(s(&file["file"])).unwrap();
        assert_eq!(i.rounds, file["rounds"].as_u64().unwrap() as u32);
        // An export is written wrapped at 64 columns with no trailing newline, exactly as TS.
        assert_eq!(i.canonical, s(&file["file"]));
    }
}
