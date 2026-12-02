//! Golden fixtures generated from the TypeScript original (`native/oracle/pa-net/gen.sh`): the
//! functions are sliced out of the repo's own files and run as written, so these tests prove
//! "ported exactly" rather than "ported the way I read it".

use std::path::PathBuf;

use pa_net::{Origin, auth, classify_join_error, join_origin, tls};
use serde_json::Value;

fn load(name: &str) -> Value {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    serde_json::from_slice(&std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())))
        .unwrap()
}

#[test]
fn http_05_login_ids_equal_the_typescript() {
    let f = load("login_id.json");
    assert_eq!(f["maxLen"], 32);
    let rows = f["rows"].as_array().unwrap();
    assert!(rows.len() >= 30);
    for r in rows {
        let input = r["input"].as_str().unwrap();
        assert_eq!(
            auth::normalize_login_id(input),
            r["output"].as_str().unwrap(),
            "{input:?}"
        );
    }
}

#[test]
fn http_01_server_origins_equal_the_typescript() {
    let f = load("server_origin.json");
    for r in f["rows"].as_array().unwrap() {
        let input = r["input"].as_str().unwrap();
        let got = Origin::parse(input).ok().map(|o| o.as_str());
        let want = r["output"].as_str().map(str::to_owned);
        assert_eq!(got, want, "{input:?}");
    }
}

#[test]
fn http_13_the_join_rule_and_the_websocket_base_equal_the_typescript() {
    let f = load("join_url.json");
    for r in f["rows"].as_array().unwrap() {
        let (origin, path) = (r["origin"].as_str().unwrap(), r["path"].as_str().unwrap());
        assert_eq!(
            join_origin(origin, path),
            r["url"].as_str().unwrap(),
            "{origin} + {path:?}"
        );
        assert_eq!(
            Origin::parse(origin).unwrap().ws_base(),
            r["ws"].as_str().unwrap(),
            "{origin}"
        );
    }
}

#[test]
fn http_15_join_error_classes_equal_the_typescript() {
    let f = load("auth_error_class.json");
    assert_eq!(f["authFailedCode"], 525);
    for r in f["rows"].as_array().unwrap() {
        let code = r["code"].as_i64();
        let msg = r["message"].as_str().unwrap_or("");
        let ctx = format!("{code:?} {msg:?}");
        assert_eq!(pa_net::is_auth(code, msg), r["auth"], "auth {ctx}");
        assert_eq!(pa_net::is_forbidden(msg), r["forbidden"], "forbidden {ctx}");
        assert_eq!(
            pa_net::is_zone_locked(msg),
            r["zoneLocked"],
            "zone-locked {ctx}"
        );
        // and the one decision the scene takes from them, in the scene's order (auth, forbidden, rest)
        let want = if r["auth"] == true {
            pa_net::JoinFailure::Auth
        } else if r["forbidden"] == true {
            pa_net::JoinFailure::Forbidden
        } else if r["zoneLocked"] == true {
            pa_net::JoinFailure::ZoneLocked
        } else {
            pa_net::JoinFailure::Other(msg.to_owned())
        };
        assert_eq!(classify_join_error(code, msg), want, "{ctx}");
    }
}

#[test]
fn http_31_trusted_certs_loader_equals_the_typescript() {
    let f = load("trusted_certs_load.json");
    for r in f["rows"].as_array().unwrap() {
        let name = r["name"].as_str().unwrap();
        let store = match r["raw"].as_str() {
            Some(raw) => tls::TrustStore::parse(raw),
            None => tls::TrustStore::load(std::path::Path::new("/nonexistent/trusted-certs.json")),
        };
        let want: std::collections::BTreeMap<String, Vec<String>> = r["loaded"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| {
                (
                    k.clone(),
                    v.as_array()
                        .unwrap()
                        .iter()
                        .map(|s| s.as_str().unwrap().to_owned())
                        .collect(),
                )
            })
            .collect();
        assert_eq!(store.hosts, want, "{name}");
    }
}

#[test]
fn http_31_the_fingerprint_equals_what_node_reports_for_the_fixture_certificate() {
    let f = load("cert_fingerprint.json");
    let pem = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(f["pemFile"].as_str().unwrap()),
    )
    .unwrap();
    // the DER inside the PEM, decoded by hand (base64 of the lines between the markers)
    use base64::Engine as _;
    let body: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
    let der = base64::engine::general_purpose::STANDARD
        .decode(body)
        .unwrap();
    assert_eq!(tls::fingerprint(&der), f["fingerprint"].as_str().unwrap());
    assert!(f["fingerprint"].as_str().unwrap().starts_with("sha256/"));
}
