//! HTTP-30, HTTP-31, HTTP-42, D15: ONE rustls `ClientConfig` on aws-lc-rs with the trust-on-first-use
//! verifier, and the `trusted-certs.json` store it consults.
//!
//! Decision per handshake, in order (http.md 3.16):
//! 1. the platform verifier accepts the chain: accept;
//! 2. else a stored `sha256/<base64>` fingerprint matches the leaf for this host NAME (no port):
//!    accept, whatever the platform said (expired, wrong name, unknown issuer: all alike);
//! 3. else fail the handshake with a typed [`TrustPrompt`] for the shell to put to the user.
//!
//! The signature of the TLS handshake is verified in every case, so a stored fingerprint proves
//! nothing to someone who holds the certificate but not its key.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use base64::Engine as _;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, DigitallySignedStruct, OtherError, SignatureScheme};
use sha2::{Digest, Sha256};

/// A certificate the user must accept or reject.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustPrompt {
    /// Host name (no port; the key of the store).
    pub host: String,
    /// `sha256/<base64>` of the leaf (Chromium's format).
    pub fingerprint: String,
    /// Human-readable reason from the verifier (`because` in the dialog text).
    pub reason: String,
    /// Common name of the leaf's subject (Chromium's `subjectName`), empty when it has none.
    pub subject: String,
    /// Common name of the leaf's issuer, empty when it has none.
    pub issuer: String,
}

impl TrustPrompt {
    /// The dialog's title, message and detail text of `promptTrustCertificate`
    /// (`certTrust.ts:84-108`), for `what` = `"server"`, `"voice server"` ...
    pub fn dialog_texts(&self, what: &str) -> (String, String, String) {
        let because = if self.reason.is_empty() {
            String::new()
        } else {
            format!(" ({})", self.reason)
        };
        let detail = format!(
            "{host} presented a certificate that is not trusted by the system{because}.\n\n\
             Subject: {subject}\n\
             Issuer:  {issuer}\n\
             Fingerprint: {fp}\n\n\
             Only trust this if you recognize the {what}. The certificate will be \
             remembered for this host; if it ever changes you will be asked again.",
            host = self.host,
            subject = self.subject,
            issuer = self.issuer,
            fp = self.fingerprint,
        );
        (
            format!("Untrusted {what} certificate"),
            format!("Trust the certificate for {}?", self.host),
            detail,
        )
    }
}

/// The error a TOFU handshake fails with; [`trust_prompt_in`] finds it again in any cause chain.
#[derive(Debug)]
struct TrustRequired(TrustPrompt);

impl fmt::Display for TrustRequired {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "certificate for {} is not trusted ({})",
            self.0.host, self.0.reason
        )
    }
}

impl std::error::Error for TrustRequired {}

/// Looks for a pending trust decision in an error and everything below it: reqwest's, yawc's and
/// tokio-rustls's wrappers all hold the rustls error somewhere down their `source()` chains, some
/// of them inside an `io::Error` (whose own `source()` skips the error it wraps, hence
/// `get_ref`).
pub fn trust_prompt_in(err: &(dyn std::error::Error + 'static)) -> Option<TrustPrompt> {
    let mut cur: Option<&(dyn std::error::Error + 'static)> = Some(err);
    let mut guard = 0;
    while let Some(e) = cur {
        guard += 1;
        if guard > 32 {
            return None;
        }
        if let Some(t) = e.downcast_ref::<TrustRequired>() {
            return Some(t.0.clone());
        }
        if let Some(rustls::Error::InvalidCertificate(CertificateError::Other(OtherError(inner)))) =
            e.downcast_ref::<rustls::Error>()
        {
            let inner: &(dyn std::error::Error + 'static) = &**inner;
            if let Some(t) = inner.downcast_ref::<TrustRequired>() {
                return Some(t.0.clone());
            }
        }
        if let Some(io) = e.downcast_ref::<std::io::Error>()
            && let Some(inner) = io.get_ref()
        {
            let inner: &(dyn std::error::Error + 'static) = inner;
            if let Some(p) = trust_prompt_in(inner) {
                return Some(p);
            }
        }
        cur = e.source();
    }
    None
}

/// `trusted-certs.json`: host → accepted fingerprints. Only an accept is remembered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrustStore {
    /// Entries.
    pub hosts: BTreeMap<String, Vec<String>>,
}

impl TrustStore {
    /// Parses the file's text with the loader's quirks (`loadTrustedCerts`, `certTrust.ts:33-48`):
    /// invalid JSON gives an empty store, `null` and primitives are ignored, a host whose value is
    /// not an array is skipped, non-string members are dropped, members are de-duplicated. A
    /// top-level ARRAY passes the original's `typeof === 'object'`, and `Object.entries` of an
    /// array yields index keys, so `[["sha256/x"]]` trusts `sha256/x` for the host `"0"`.
    pub fn parse(text: &str) -> TrustStore {
        use serde_json::Value;
        let mut store = TrustStore::default();
        let Ok(parsed) = serde_json::from_str::<Value>(text) else {
            return store;
        };
        let entries: Vec<(String, Value)> = match parsed {
            Value::Object(map) => map.into_iter().collect(),
            Value::Array(items) => items
                .into_iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v))
                .collect(),
            _ => return store,
        };
        for (host, fps) in entries {
            let Value::Array(fps) = fps else { continue };
            let mut seen: Vec<String> = Vec::new();
            for f in fps {
                if let Value::String(s) = f
                    && !seen.contains(&s)
                {
                    seen.push(s);
                }
            }
            store.hosts.insert(host, seen);
        }
        store
    }

    /// Loads the file: a missing or unreadable file is an empty store ("a rejected cert will
    /// simply re-prompt").
    pub fn load(path: &Path) -> TrustStore {
        match std::fs::read_to_string(path) {
            Ok(text) => TrustStore::parse(&text),
            Err(_) => TrustStore::default(),
        }
    }

    /// The file's text: compact `JSON.stringify` of `{host: [fingerprints]}`.
    pub fn to_json(&self) -> String {
        serde_json::to_string(&self.hosts).unwrap_or_else(|_| "{}".to_owned())
    }

    /// Persists, atomically (temp file in the same directory, then rename): the original
    /// overwrites in place, the format is identical.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let dir = path.parent().filter(|p| !p.as_os_str().is_empty());
        if let Some(dir) = dir {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension(format!("json.tmp{}", std::process::id()));
        std::fs::write(&tmp, self.to_json())?;
        match std::fs::rename(&tmp, path) {
            Ok(()) => Ok(()),
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                Err(e)
            }
        }
    }

    /// Remembers an accepted fingerprint.
    pub fn accept(&mut self, host: &str, fingerprint: &str) {
        let v = self.hosts.entry(host.to_owned()).or_default();
        if !v.iter().any(|f| f == fingerprint) {
            v.push(fingerprint.to_owned());
        }
    }

    /// `isTrusted`: exact string equality, nothing validated.
    pub fn is_trusted(&self, host: &str, fingerprint: &str) -> bool {
        self.hosts
            .get(host)
            .is_some_and(|v| v.iter().any(|f| f == fingerprint))
    }
}

/// A live, shared trust store: the verifier inside every TLS config built from it sees an accept
/// the moment it is made, so no connection needs rebuilding after the user says yes.
#[derive(Debug, Clone, Default)]
pub struct TrustHandle {
    inner: Arc<RwLock<TrustStore>>,
    path: Option<Arc<PathBuf>>,
}

impl TrustHandle {
    /// A handle over `store`, persisted to `path` after every [`accept`](Self::accept) when given.
    pub fn new(store: TrustStore, path: Option<PathBuf>) -> TrustHandle {
        TrustHandle {
            inner: Arc::new(RwLock::new(store)),
            path: path.map(Arc::new),
        }
    }

    /// Loads `path` and keeps writing it.
    pub fn open(path: &Path) -> TrustHandle {
        TrustHandle::new(TrustStore::load(path), Some(path.to_path_buf()))
    }

    /// Whether `fingerprint` was accepted for `host`.
    pub fn is_trusted(&self, host: &str, fingerprint: &str) -> bool {
        self.inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_trusted(host, fingerprint)
    }

    /// Remembers an accept and writes the file; a write failure is swallowed ("trust still holds
    /// for this session") and reported as `false`.
    pub fn accept(&self, host: &str, fingerprint: &str) -> bool {
        let mut g = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        g.accept(host, fingerprint);
        match &self.path {
            Some(p) => g.save(p).is_ok(),
            None => true,
        }
    }

    /// A copy of the current entries.
    pub fn snapshot(&self) -> TrustStore {
        self.inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

/// `sha256/<base64>` of a DER certificate: Chromium's `Certificate.fingerprint`.
pub fn fingerprint(der: &[u8]) -> String {
    let digest = Sha256::digest(der);
    format!(
        "sha256/{}",
        base64::engine::general_purpose::STANDARD.encode(digest)
    )
}

/// The host name the store is keyed by, from the name the connection was made for.
fn host_of(name: &ServerName<'_>) -> String {
    match name {
        ServerName::DnsName(d) => d.as_ref().to_ascii_lowercase(),
        ServerName::IpAddress(ip) => std::net::IpAddr::from(*ip).to_string(),
        _ => String::new(),
    }
}

// ---- the verifier -------------------------------------------------------------------------------

#[derive(Debug)]
struct TofuVerifier {
    /// `None` when the platform offers no usable verifier (no roots could be loaded): then every
    /// certificate is a TOFU decision, which is the honest answer.
    platform: Option<Arc<dyn ServerCertVerifier>>,
    trust: TrustHandle,
    algs: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for TofuVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let why = match &self.platform {
            Some(p) => {
                match p.verify_server_cert(
                    end_entity,
                    intermediates,
                    server_name,
                    ocsp_response,
                    now,
                ) {
                    Ok(ok) => return Ok(ok),
                    Err(e) => e.to_string(),
                }
            }
            None => "no platform verifier".to_owned(),
        };
        let host = host_of(server_name);
        let fp = fingerprint(end_entity.as_ref());
        if self.trust.is_trusted(&host, &fp) {
            return Ok(ServerCertVerified::assertion());
        }
        let (subject, issuer) = leaf_names(end_entity.as_ref());
        Err(rustls::Error::InvalidCertificate(CertificateError::Other(
            OtherError(Arc::new(TrustRequired(TrustPrompt {
                host,
                fingerprint: fp,
                reason: why,
                subject,
                issuer,
            }))),
        )))
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.algs)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algs)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algs.supported_schemes()
    }
}

fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

fn build(
    trust: &TrustHandle,
    extra_roots: Vec<CertificateDer<'static>>,
) -> Arc<rustls::ClientConfig> {
    let provider = provider();
    let platform: Option<Arc<dyn ServerCertVerifier>> =
        match rustls_platform_verifier::Verifier::new_with_extra_roots(
            extra_roots,
            provider.clone(),
        ) {
            Ok(v) => Some(Arc::new(v)),
            Err(e) => {
                tracing::warn!(
                    "no platform certificate verifier ({e}); every certificate is a TOFU decision"
                );
                None
            }
        };
    let verifier = TofuVerifier {
        platform,
        trust: trust.clone(),
        algs: provider.signature_verification_algorithms,
    };
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("aws-lc-rs supports the default protocol versions")
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth();
    Arc::new(config)
}

/// The one client config with the TOFU verifier, over a snapshot of `store`. Use
/// [`tofu_client_config_for`] when accepts must take effect on connections made afterwards.
pub fn tofu_client_config(store: &TrustStore) -> Arc<rustls::ClientConfig> {
    build(&TrustHandle::new(store.clone(), None), Vec::new())
}

/// The config over a live [`TrustHandle`]: an accept is seen by the next handshake.
pub fn tofu_client_config_for(handle: &TrustHandle) -> Arc<rustls::ClientConfig> {
    build(handle, Vec::new())
}

/// As [`tofu_client_config_for`] with extra roots the platform verifier trusts besides the
/// system's (tests use it for a private root; a deployment may too).
pub fn tofu_client_config_with_roots(
    handle: &TrustHandle,
    roots: Vec<CertificateDer<'static>>,
) -> Arc<rustls::ClientConfig> {
    build(handle, roots)
}

// ---- reading names out of a certificate ----------------------------------------------------------

/// `(subject CN, issuer CN)` of a DER certificate, `""` for a name without one.
fn leaf_names(der: &[u8]) -> (String, String) {
    parse_names(der).unwrap_or_default()
}

/// One DER TLV: `(tag, content, rest)`.
fn tlv(b: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, rest) = b.split_first()?;
    let (&l0, rest) = rest.split_first()?;
    let (len, rest) = if l0 < 0x80 {
        (usize::from(l0), rest)
    } else {
        let n = usize::from(l0 & 0x7f);
        if n == 0 || n > 4 || rest.len() < n {
            return None;
        }
        let mut len = 0usize;
        for &x in &rest[..n] {
            len = (len << 8) | usize::from(x);
        }
        (len, &rest[n..])
    };
    if rest.len() < len {
        return None;
    }
    Some((tag, &rest[..len], &rest[len..]))
}

fn parse_names(der: &[u8]) -> Option<(String, String)> {
    let (_, cert, _) = tlv(der)?;
    let (_, tbs, _) = tlv(cert)?;
    // [0] version (optional), serialNumber, signature, issuer, validity, subject
    let (tag, _, next) = tlv(tbs)?;
    let rest = if tag == 0xA0 { next } else { tbs };
    let (_, _, rest) = tlv(rest)?;
    let (_, _, rest) = tlv(rest)?;
    let (_, issuer, rest) = tlv(rest)?;
    let (_, _, rest) = tlv(rest)?;
    let (_, subject, _) = tlv(rest)?;
    Some((common_name(subject), common_name(issuer)))
}

/// The first CN (OID 2.5.4.3) of a `Name`.
fn common_name(mut name: &[u8]) -> String {
    const CN: [u8; 3] = [0x55, 0x04, 0x03];
    while let Some((_, set, rest)) = tlv(name) {
        name = rest;
        let mut set = set;
        while let Some((_, atv, srest)) = tlv(set) {
            set = srest;
            if let Some((0x06, oid, value)) = tlv(atv)
                && oid == CN
                && let Some((tag, text, _)) = tlv(value)
            {
                return decode_string(tag, text);
            }
        }
    }
    String::new()
}

fn decode_string(tag: u8, text: &[u8]) -> String {
    if tag == 0x1E {
        let units: Vec<u16> = text
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes(*c))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8_lossy(text).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_31_trusted_certs_loader_quirks() {
        let fp = "sha256/x";
        let s = TrustStore::parse(
            r#"{"a.example":["sha256/x","sha256/x",3,"sha256/y"],"b":"nope","c":[]}"#,
        );
        assert_eq!(s.hosts["a.example"], ["sha256/x", "sha256/y"]);
        assert!(!s.hosts.contains_key("b"));
        assert_eq!(s.hosts["c"], Vec::<String>::new());
        // an array of arrays loads as host "0"
        let s = TrustStore::parse(r#"[["sha256/x"]]"#);
        assert!(s.is_trusted("0", fp));
        // an array of strings loads nothing
        assert!(TrustStore::parse(r#"["a"]"#).hosts.is_empty());
        for junk in ["", "null", "7", "\"s\"", "{not json", "true"] {
            assert!(TrustStore::parse(junk).hosts.is_empty(), "{junk:?}");
        }
    }

    #[test]
    fn http_31_store_round_trips_through_an_atomic_save() {
        let dir = std::env::temp_dir().join(format!("pa-net-trust-{}", std::process::id()));
        let path = dir.join("trusted-certs.json");
        let mut s = TrustStore::default();
        s.accept("h", "sha256/abc=");
        s.accept("h", "sha256/abc=");
        s.accept("i", "sha256/def=");
        s.save(&path).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            r#"{"h":["sha256/abc="],"i":["sha256/def="]}"#
        );
        assert_eq!(TrustStore::load(&path), s);
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            1,
            "no temp file left behind"
        );
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            TrustStore::load(&path).hosts.is_empty(),
            "missing file = empty store"
        );
    }

    #[test]
    fn http_31_fingerprint_is_chromiums_sha256_base64() {
        // SHA-256 of the empty string, base64.
        assert_eq!(
            fingerprint(b""),
            "sha256/47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU="
        );
    }

    #[test]
    fn handle_accept_is_seen_by_clones_and_persisted() {
        let dir = std::env::temp_dir().join(format!("pa-net-handle-{}", std::process::id()));
        let path = dir.join("t.json");
        let h = TrustHandle::open(&path);
        let h2 = h.clone();
        assert!(!h2.is_trusted("x", "sha256/q"));
        assert!(h.accept("x", "sha256/q"));
        assert!(h2.is_trusted("x", "sha256/q"));
        assert!(TrustHandle::open(&path).is_trusted("x", "sha256/q"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dialog_text_is_the_originals() {
        let p = TrustPrompt {
            host: "h".into(),
            fingerprint: "sha256/f".into(),
            reason: "r".into(),
            subject: "s".into(),
            issuer: "i".into(),
        };
        let (title, message, detail) = p.dialog_texts("server");
        assert_eq!(title, "Untrusted server certificate");
        assert_eq!(message, "Trust the certificate for h?");
        assert!(detail.starts_with("h presented a certificate that is not trusted by the system (r).\n\nSubject: s\nIssuer:  i\nFingerprint: sha256/f\n\nOnly trust this if you recognize the server."));
        let q = TrustPrompt {
            reason: String::new(),
            ..p
        };
        assert!(
            q.dialog_texts("x")
                .2
                .starts_with("h presented a certificate that is not trusted by the system.\n")
        );
    }
}
