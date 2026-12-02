//! One-way, read-only import of the Electron profile (shell.md 5.6, D26, SHELL-02).
//!
//! The Electron `userData` directory is opened for reading only: no write, no lock, no delete, no
//! migration; the files are read whole and a truncated one (the Electron app writing at that
//! moment) parses as invalid and is read once more. What is imported: `serverUrl` and
//! `closeToTray` from `pixel-config.json`, the fingerprints of `trusted-certs.json`, the
//! TimeTracking base URL and user name from `timetracking.json`, and, only when Chromium's
//! `os_crypt` decryption succeeds, the bearer token and the TimeTracking password. Any failure of
//! the secrets is absence ("sign in again"), never a partial secret.

use std::io::Read;
use std::path::Path;
use std::time::Duration;

use serde_json::Value;
use url::Url;

use crate::notify::slice_utf16;

/// Most that is read from any one file; every real file is a few hundred bytes.
const MAX_FILE: u64 = 1024 * 1024;
/// The bearer token is bounded and must be printable (see [`plausible_secret`]).
const MAX_TOKEN: usize = 4096;

/// What could be imported. Secrets only when os_crypt decryption succeeded.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImportReport {
    /// `serverUrl` from pixel-config.json.
    pub server_url: Option<String>,
    /// `closeToTray`.
    pub close_to_tray: Option<bool>,
    /// trusted-certs: host -> `sha256/<base64>` fingerprints, in the order JavaScript's
    /// `Object.entries` yields them (array-of-arrays quirk -> host "0").
    pub trusted_certs: Vec<(String, String)>,
    /// TimeTracking base URL, normalised.
    pub timetracking_url: Option<String>,
    /// TimeTracking user.
    pub timetracking_user: Option<String>,
    /// TimeTracking password, if decryption succeeded.
    pub timetracking_password: Option<String>,
    /// The decrypted desktop bearer, if decryption succeeded (else "sign in again").
    pub token: Option<String>,
}

/// Where the keyring-held `os_crypt` password comes from. Asked only when a file actually needs it,
/// so a profile without secrets never touches the keyring.
pub trait KeyProvider {
    /// The password `os_crypt` derived its key from, for this flavour.
    fn password(&self, flavor: os_crypt::Flavor) -> Option<Vec<u8>>;
}

/// No keyring: v11 (Linux) and mac blobs stay undecryptable.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoKeys;
impl KeyProvider for NoKeys {
    fn password(&self, _flavor: os_crypt::Flavor) -> Option<Vec<u8>> {
        None
    }
}

/// The OS keyring: the Secret Service on Linux (item attribute `application`), the Keychain on
/// macOS (`<App> Safe Storage`), nothing on Windows (DPAPI and AES-GCM are not implemented).
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemKeys;

/// The application names the Electron app may have presented to Chromium (P-07: unconfirmed).
pub const ELECTRON_APP_NAMES: [&str; 3] = ["Pixel Agents", "pixel-agents", "@pixel/desktop"];

impl KeyProvider for SystemKeys {
    fn password(&self, flavor: os_crypt::Flavor) -> Option<Vec<u8>> {
        #[cfg(target_os = "linux")]
        if flavor == os_crypt::Flavor::Linux {
            let conn = zbus::blocking::Connection::session().ok()?;
            return secret_service_password(&conn, &ELECTRON_APP_NAMES);
        }
        #[cfg(target_os = "macos")]
        if flavor == os_crypt::Flavor::Mac {
            for name in ELECTRON_APP_NAMES {
                let e = keyring::Entry::new(&format!("{name} Safe Storage"), name).ok()?;
                if let Ok(p) = e.get_password() {
                    return Some(p.into_bytes());
                }
            }
        }
        let _ = flavor;
        None
    }
}

/// Reads Chromium's `os_crypt` password from the Secret Service over `conn`: the first unlocked
/// item whose `application` attribute is one of `names`. Locked items are skipped (an import must
/// not raise an unlock prompt). The plain transfer algorithm is used; the bus is the user's own
/// session bus.
#[cfg(target_os = "linux")]
pub fn secret_service_password(
    conn: &zbus::blocking::Connection,
    names: &[&str],
) -> Option<Vec<u8>> {
    use std::collections::HashMap;
    use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
    const SVC: &str = "org.freedesktop.secrets";
    let (_out, session): (OwnedValue, OwnedObjectPath) = conn
        .call_method(
            Some(SVC),
            "/org/freedesktop/secrets",
            Some("org.freedesktop.Secret.Service"),
            "OpenSession",
            &("plain", Value::from("")),
        )
        .ok()?
        .body()
        .deserialize()
        .ok()?;
    for name in names {
        let attrs: HashMap<&str, &str> = HashMap::from([("application", *name)]);
        let found: zbus::Result<(Vec<OwnedObjectPath>, Vec<OwnedObjectPath>)> = conn
            .call_method(
                Some(SVC),
                "/org/freedesktop/secrets",
                Some("org.freedesktop.Secret.Service"),
                "SearchItems",
                &(attrs,),
            )
            .and_then(|m| m.body().deserialize());
        let Ok((unlocked, _locked)) = found else {
            continue;
        };
        for item in unlocked {
            let secret: zbus::Result<(OwnedObjectPath, Vec<u8>, Vec<u8>, String)> = conn
                .call_method(
                    Some(SVC),
                    item.as_ref(),
                    Some("org.freedesktop.Secret.Item"),
                    "GetSecret",
                    &(&session,),
                )
                .and_then(|m| m.body().deserialize());
            if let Ok((_, _, value, _)) = secret
                && !value.is_empty()
            {
                return Some(value);
            }
        }
    }
    None
}

/// Chromium `os_crypt` (shell.md 5.3): `v10`/`v11` + AES-128-CBC.
pub mod os_crypt {
    use aes::Aes128;
    use cbc::cipher::{BlockModeDecrypt, KeyIvInit, block_padding::Pkcs7};
    use sha1::Sha1;

    /// Which OS wrote the blob; decides the PBKDF2 iteration count and who may use `v10`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Flavor {
        /// Linux: 1 iteration; `v10` is the fallback password `peanuts`, `v11` the keyring's.
        Linux,
        /// macOS: 1003 iterations; `v10` with the Keychain's password.
        Mac,
    }

    impl Flavor {
        /// The flavour of this build's OS.
        pub const fn current() -> Flavor {
            if cfg!(target_os = "macos") {
                Flavor::Mac
            } else {
                Flavor::Linux
            }
        }
        const fn iterations(self) -> u32 {
            match self {
                Flavor::Linux => 1,
                Flavor::Mac => 1003,
            }
        }
    }

    /// Decrypts one blob. `keyring_password` is the keyring-held password where the prefix needs it
    /// (Linux `v11`, macOS `v10`). Any failure, a wrong key included, is `None`; the caller must
    /// still check that the plaintext is plausible, because one wrong key in 256 happens to leave
    /// valid padding behind.
    pub fn decrypt(
        flavor: Flavor,
        blob: &[u8],
        keyring_password: Option<&[u8]>,
    ) -> Option<Vec<u8>> {
        let (prefix, body) = blob.split_at_checked(3)?;
        if body.is_empty() || body.len() % 16 != 0 {
            return None;
        }
        let password: &[u8] = match (flavor, prefix) {
            (Flavor::Linux, b"v10") => b"peanuts",
            (Flavor::Linux, b"v11") | (Flavor::Mac, b"v10") => keyring_password?,
            _ => return None,
        };
        let mut key = [0u8; 16];
        pbkdf2::pbkdf2_hmac::<Sha1>(password, b"saltysalt", flavor.iterations(), &mut key);
        let iv = [0x20u8; 16];
        cbc::Decryptor::<Aes128>::new(&key.into(), &iv.into())
            .decrypt_padded_vec::<Pkcs7>(body)
            .ok()
    }
}

/// Chromium os_crypt decryption (Linux flavour); any failure is `None`, never a partial secret.
/// `password` is the keyring-held password, used for `v11` only (`v10` is `peanuts`).
pub fn os_crypt_decrypt(blob: &[u8], password: &[u8]) -> Option<Vec<u8>> {
    os_crypt::decrypt(os_crypt::Flavor::Linux, blob, Some(password))
}

/// A decrypted secret is accepted only when it is non-empty UTF-8 without control characters. A
/// wrong key that happened to leave valid padding produces noise, and noise must read as "sign in
/// again", never as a token.
fn plausible_secret(bytes: Vec<u8>, max: usize) -> Option<String> {
    let s = String::from_utf8(bytes).ok()?;
    (!s.is_empty() && s.len() <= max && !s.chars().any(char::is_control)).then_some(s)
}

fn read_limited(path: &Path) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_FILE)
        .read_to_end(&mut buf)
        .ok()?;
    Some(buf)
}

/// Reads `path` and parses JSON; a parse failure is retried once after a short pause (the file may
/// have been caught mid-write).
fn read_json(path: &Path) -> Option<Value> {
    for attempt in 0..2 {
        let bytes = read_limited(path)?;
        if let Ok(v) = serde_json::from_slice::<Value>(&bytes) {
            return Some(v);
        }
        if attempt == 0 {
            std::thread::sleep(Duration::from_millis(40));
        }
    }
    None
}

/// `normalizeBaseUrl` of `timetracking/settings.ts` (shell.md 5.4): an http(s) URL, trailing
/// slashes then a trailing `/api` removed from the path, query and fragment dropped, `''` for
/// anything else. Returned as `None` for `''`.
pub fn normalize_base_url(raw: &str) -> Option<String> {
    if raw.encode_utf16().count() > 300 {
        return None;
    }
    let trimmed = raw.trim_matches(|c: char| {
        // JS `trim`
        matches!(
            c,
            '\t' | '\u{b}'
                | '\u{c}'
                | ' '
                | '\u{a0}'
                | '\u{feff}'
                | '\n'
                | '\r'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{1680}'
                | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
        )
    });
    if trimmed.is_empty() {
        return None;
    }
    let url = Url::parse(trimmed).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let path = url.path().trim_end_matches('/');
    let path = match path.len().checked_sub(4) {
        Some(i) if path.is_char_boundary(i) && path[i..].eq_ignore_ascii_case("/api") => &path[..i],
        _ => path,
    };
    Some(format!("{}{}", url.origin().ascii_serialization(), path))
}

/// JavaScript's `Object.entries` order for a parsed JSON object: array-index keys ascending first,
/// then the rest in insertion order.
fn js_entries(v: &Value) -> Vec<(String, &Value)> {
    match v {
        Value::Object(m) => {
            let is_index = |k: &str| {
                k.parse::<u32>()
                    .is_ok_and(|n| n != u32::MAX && n.to_string() == k)
            };
            let mut idx: Vec<(u32, &String, &Value)> = m
                .iter()
                .filter(|(k, _)| is_index(k))
                .map(|(k, v)| (k.parse().unwrap_or(0), k, v))
                .collect();
            idx.sort_by_key(|(n, _, _)| *n);
            let mut out: Vec<(String, &Value)> =
                idx.into_iter().map(|(_, k, v)| (k.clone(), v)).collect();
            out.extend(
                m.iter()
                    .filter(|(k, _)| !is_index(k))
                    .map(|(k, v)| (k.clone(), v)),
            );
            out
        }
        Value::Array(a) => a
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        _ => Vec::new(),
    }
}

fn trusted_certs(v: &Value) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (host, fps) in js_entries(v) {
        let Value::Array(fps) = fps else { continue };
        let mut seen: Vec<&str> = Vec::new();
        for fp in fps.iter().filter_map(Value::as_str) {
            if !seen.contains(&fp) {
                seen.push(fp);
                out.push((host.clone(), fp.to_owned()));
            }
        }
    }
    out
}

/// The Electron `userData` directory, opened read-only.
pub struct ElectronProfile;

impl ElectronProfile {
    /// Reads (never writes, never locks) the profile at `path`, asking the OS keyring for the
    /// `os_crypt` password only if a secret file needs it.
    pub fn read(path: &Path) -> ImportReport {
        Self::read_with(path, &SystemKeys)
    }

    /// [`ElectronProfile::read`] with an explicit key provider (tests, other keyrings).
    pub fn read_with(path: &Path, keys: &dyn KeyProvider) -> ImportReport {
        let mut r = ImportReport::default();
        if let Some(Value::Object(cfg)) = read_json(&path.join("pixel-config.json")) {
            r.server_url = cfg
                .get("serverUrl")
                .and_then(Value::as_str)
                .map(str::to_owned);
            r.close_to_tray = cfg.get("closeToTray").and_then(Value::as_bool);
        }
        if let Some(v) = read_json(&path.join("trusted-certs.json")) {
            r.trusted_certs = trusted_certs(&v);
        }
        if let Some(Value::Object(tt)) = read_json(&path.join("timetracking.json")) {
            r.timetracking_url = tt
                .get("baseUrl")
                .and_then(Value::as_str)
                .and_then(normalize_base_url);
            r.timetracking_user = tt
                .get("username")
                .and_then(Value::as_str)
                .map(|u| slice_utf16(u, 200))
                .filter(|u| !u.is_empty());
        }
        let flavor = os_crypt::Flavor::current();
        let decrypt = |file: &str| -> Option<Vec<u8>> {
            let blob = read_limited(&path.join(file))?;
            // Ask the keyring only for a blob that needs it (Linux v11, macOS v10).
            let needs_key = matches!(
                (flavor, blob.get(..3)),
                (os_crypt::Flavor::Linux, Some(b"v11")) | (os_crypt::Flavor::Mac, Some(b"v10"))
            );
            let pw = if needs_key {
                Some(keys.password(flavor)?)
            } else {
                None
            };
            os_crypt::decrypt(flavor, &blob, pw.as_deref())
        };
        r.token = decrypt("pixel-token.bin").and_then(|b| plausible_secret(b, MAX_TOKEN));
        r.timetracking_password = decrypt("timetracking-secrets.bin")
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v.get("password").and_then(Value::as_str).map(str::to_owned))
            .filter(|p| !p.is_empty() && p.len() <= MAX_TOKEN);
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use std::path::PathBuf;

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/platform")
    }
    fn json(name: &str) -> Value {
        serde_json::from_slice(&std::fs::read(fixtures().join(name)).unwrap()).unwrap()
    }
    fn b64(s: &str) -> Vec<u8> {
        base64::engine::general_purpose::STANDARD.decode(s).unwrap()
    }

    #[test]
    fn shell_13_os_crypt_vectors_from_node_decrypt() {
        let f = json("os-crypt.json");
        let vectors = f["vectors"].as_array().unwrap();
        assert!(vectors.len() >= 12);
        for v in vectors {
            let flavor = match v["flavor"].as_str().unwrap() {
                "linux" => os_crypt::Flavor::Linux,
                _ => os_crypt::Flavor::Mac,
            };
            let got = os_crypt::decrypt(
                flavor,
                &b64(v["blob"].as_str().unwrap()),
                Some(v["password"].as_str().unwrap().as_bytes()),
            );
            assert_eq!(
                got.as_deref(),
                Some(v["plain"].as_str().unwrap().as_bytes()),
                "{v}"
            );
            if flavor == os_crypt::Flavor::Linux {
                let plain = os_crypt_decrypt(
                    &b64(v["blob"].as_str().unwrap()),
                    v["password"].as_str().unwrap().as_bytes(),
                );
                assert_eq!(
                    plain.as_deref(),
                    Some(v["plain"].as_str().unwrap().as_bytes())
                );
            }
        }
    }

    #[test]
    fn shell_13_every_failure_is_none() {
        let f = json("os-crypt.json");
        for c in f["failures"].as_array().unwrap() {
            let flavor = if c["flavor"] == "mac" {
                os_crypt::Flavor::Mac
            } else {
                os_crypt::Flavor::Linux
            };
            let got = os_crypt::decrypt(
                flavor,
                &b64(c["blob"].as_str().unwrap()),
                Some(c["password"].as_str().unwrap().as_bytes()),
            );
            // A wrong key can, one time in 256, leave valid padding; the plausibility gate is what
            // protects the token, so the contract is "None or implausible".
            assert!(
                got.is_none_or(|g| plausible_secret(g, MAX_TOKEN).is_none()),
                "{}",
                c["name"]
            );
        }
        // v11 without any keyring password, and a v10 blob on a flavour that never writes v10.
        let v11 = b64(json("os-crypt.json")["vectors"][1]["blob"]
            .as_str()
            .unwrap());
        assert_eq!(os_crypt::decrypt(os_crypt::Flavor::Linux, &v11, None), None);
        assert_eq!(
            os_crypt::decrypt(os_crypt::Flavor::Mac, &v11, Some(b"x")),
            None
        );
    }

    #[test]
    fn plausibility_gate_rejects_noise() {
        assert_eq!(
            plausible_secret(b"tok_123".to_vec(), 64).as_deref(),
            Some("tok_123")
        );
        for bad in [
            vec![],
            vec![0xff, 0xfe],
            b"a\x00b".to_vec(),
            b"line\nbreak".to_vec(),
            vec![b'a'; 100],
        ] {
            assert_eq!(plausible_secret(bad, 64), None);
        }
    }

    #[test]
    fn shell_33_base_url_matches_the_typescript() {
        let f = json("base-url.json");
        for c in f["cases"].as_array().unwrap() {
            let want = c["output"].as_str().unwrap();
            let got = normalize_base_url(c["input"].as_str().unwrap()).unwrap_or_default();
            assert_eq!(got, want, "input {}", c["input"]);
        }
    }

    /// The v10 profile fixtures decrypt with the fallback password, so no keyring is involved.
    #[test]
    fn shell_02_import_matches_what_the_typescript_reads() {
        let expected = json("profile-expected.json");
        for (name, want) in expected["cases"].as_object().unwrap() {
            let r = ElectronProfile::read_with(&fixtures().join(name), &NoKeys);
            let s = |k: &str| want[k].as_str().map(str::to_owned);
            assert_eq!(r.server_url, s("serverUrl"), "{name} serverUrl");
            assert_eq!(
                r.close_to_tray,
                want["closeToTray"].as_bool(),
                "{name} closeToTray"
            );
            assert_eq!(r.timetracking_url, s("ttBaseUrl"), "{name} ttBaseUrl");
            assert_eq!(r.timetracking_user, s("ttUsername"), "{name} ttUsername");
            let trusted: Vec<(String, String)> = want["trusted"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| {
                    (
                        p[0].as_str().unwrap().to_owned(),
                        p[1].as_str().unwrap().to_owned(),
                    )
                })
                .collect();
            assert_eq!(r.trusted_certs, trusted, "{name} trusted");
        }
    }

    #[test]
    fn shell_02_the_array_of_arrays_quirk_yields_host_zero() {
        let r = ElectronProfile::read_with(&fixtures().join("profile-quirks"), &NoKeys);
        assert_eq!(
            r.trusted_certs,
            [
                ("0".to_owned(), "sha256/ZZZZ".to_owned()),
                ("0".to_owned(), "sha256/YYYY".to_owned())
            ]
        );
    }

    #[test]
    fn shell_13_secrets_import_only_when_decryption_succeeds() {
        let secrets = &json("profile-expected.json")["secrets"]["profile-full"];
        // v10 blobs are the Linux fallback ('peanuts'), so no keyring is asked.
        if os_crypt::Flavor::current() == os_crypt::Flavor::Linux {
            let r = ElectronProfile::read_with(&fixtures().join("profile-full"), &NoKeys);
            assert_eq!(r.token.as_deref(), secrets["token"].as_str());
            assert_eq!(
                r.timetracking_password.as_deref(),
                secrets["ttPassword"].as_str()
            );
        }
        // Undecryptable blobs: absence, never a partial secret.
        let r = ElectronProfile::read_with(&fixtures().join("profile-quirks"), &NoKeys);
        assert_eq!((r.token, r.timetracking_password), (None, None));
        // The keyring is not asked for a profile with no secret files.
        struct Boom;
        impl KeyProvider for Boom {
            fn password(&self, _: os_crypt::Flavor) -> Option<Vec<u8>> {
                panic!("the keyring must not be asked")
            }
        }
        let r = ElectronProfile::read_with(&fixtures().join("profile-mixed"), &Boom);
        assert_eq!(r.token, None);
    }

    #[test]
    fn shell_02_a_missing_corrupt_or_empty_profile_is_an_empty_report() {
        for d in ["profile-empty", "profile-corrupt", "does-not-exist"] {
            let r = ElectronProfile::read_with(&fixtures().join(d), &NoKeys);
            assert_eq!(r, ImportReport::default(), "{d}");
        }
    }

    #[test]
    fn shell_02_import_never_touches_the_source() {
        use sha1::{Digest, Sha1};
        fn snapshot(dir: &Path) -> Vec<(String, String, std::time::SystemTime)> {
            let mut v: Vec<_> = std::fs::read_dir(dir)
                .unwrap()
                .map(|e| {
                    let e = e.unwrap();
                    let md = e.metadata().unwrap();
                    let h = Sha1::digest(std::fs::read(e.path()).unwrap());
                    (
                        e.file_name().to_string_lossy().into_owned(),
                        h.iter().map(|b| format!("{b:02x}")).collect::<String>(),
                        md.modified().unwrap(),
                    )
                })
                .collect();
            v.sort();
            v
        }
        let dir = fixtures().join("profile-full");
        let before = snapshot(&dir);
        let _ = ElectronProfile::read_with(&dir, &NoKeys);
        assert_eq!(snapshot(&dir), before);
        // No file was added either (no lock file, no temp file).
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), before.len());
    }
}
