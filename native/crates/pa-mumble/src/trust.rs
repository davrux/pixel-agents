//! Trust on first use for the Mumble socket (MUMBLE-04).
//!
//! On every connect the server's leaf certificate is pinned by its SHA-256 fingerprint
//! (`sha256/<base64>`, the format of the app's own `trusted-certs.json`, which is the same file).
//! An unknown fingerprint puts a question to the user (default Cancel) and an accept is
//! remembered. EVERY certificate is asked about on first use, including CA-valid ones: the socket
//! never consults the system trust store (spec 6.5, kept as specified).
//!
//! The question is asked after the TLS handshake and counts against the 10 s handshake timer, as
//! in the original; an answer that comes too late is still remembered, so the next attempt passes.

use futures_util::future::BoxFuture;
use pa_net::tls::{TrustHandle, TrustPrompt, fingerprint};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

/// Puts a certificate to the user. The default answer is no.
pub trait TrustDecider: Send + Sync {
    /// `true` only for an explicit "Trust and Connect".
    fn decide(&self, prompt: TrustPrompt) -> BoxFuture<'static, bool>;
}

/// A decider that never trusts (nothing to ask with).
#[derive(Debug, Default, Clone, Copy)]
pub struct Distrust;

impl TrustDecider for Distrust {
    fn decide(&self, _prompt: TrustPrompt) -> BoxFuture<'static, bool> {
        Box::pin(async { false })
    }
}

/// The pinning step of one connection.
pub trait PeerVerifier: Send + Sync {
    /// Whether the connection may proceed, given the leaf certificate (DER).
    fn verify(&self, leaf: Option<Vec<u8>>) -> BoxFuture<'static, bool>;
}

type Pending = Arc<Mutex<HashMap<String, watch::Receiver<Option<bool>>>>>;

/// The trust store, the question to the user, and the de-duplication of that question: concurrent
/// connections for the same host and fingerprint share one dialog.
#[derive(Clone)]
pub struct TrustGate {
    trust: TrustHandle,
    decider: Arc<dyn TrustDecider>,
    pending: Pending,
}

impl TrustGate {
    /// A gate over `trust` asking `decider`.
    pub fn new(trust: TrustHandle, decider: Arc<dyn TrustDecider>) -> Self {
        Self {
            trust,
            decider,
            pending: Arc::default(),
        }
    }

    /// The verifier for a connection to `host` (the key of the store: the configured string).
    pub fn verifier(&self, host: &str) -> Arc<dyn PeerVerifier> {
        Arc::new(HostVerifier {
            gate: self.clone(),
            host: host.to_owned(),
        })
    }
}

struct HostVerifier {
    gate: TrustGate,
    host: String,
}

impl PeerVerifier for HostVerifier {
    fn verify(&self, leaf: Option<Vec<u8>>) -> BoxFuture<'static, bool> {
        let gate = self.gate.clone();
        let host = self.host.clone();
        Box::pin(async move {
            let Some(der) = leaf else {
                return false;
            };
            let fp = fingerprint(&der);
            if gate.trust.is_trusted(&host, &fp) {
                return true;
            }
            let key = format!("{host}|{fp}");
            let mut rx = {
                let mut pending = gate
                    .pending
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(rx) = pending.get(&key) {
                    rx.clone()
                } else {
                    let (tx, rx) = watch::channel(None);
                    pending.insert(key.clone(), rx.clone());
                    let (subject, issuer) = describe(&der);
                    let prompt = TrustPrompt {
                        host: host.clone(),
                        fingerprint: fp.clone(),
                        reason: String::new(),
                        subject,
                        issuer,
                    };
                    let g = gate.clone();
                    let decision = g.decider.decide(prompt);
                    // A task of its own: the connection may give up (the handshake timer) while the
                    // dialog is still open, and a late accept must still be remembered.
                    tokio::spawn(async move {
                        let ok = decision.await;
                        if ok {
                            g.trust.accept(&host, &fp);
                        }
                        let _ = tx.send(Some(ok));
                        g.pending
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .remove(&key);
                    });
                    rx
                }
            };
            match rx.wait_for(Option::is_some).await {
                Ok(v) => (*v).unwrap_or(false),
                Err(_) => false,
            }
        })
    }
}

/// `(subject, issuer)` as the dialog shows them: `CN=…, O=…`, else the subject alternative names,
/// else `(unknown)`; the issuer else `(self-signed)`.
pub fn describe(der: &[u8]) -> (String, String) {
    let Some(c) = parse_cert(der) else {
        return ("(unknown)".to_owned(), "(self-signed)".to_owned());
    };
    let subject = if !c.subject.is_empty() {
        c.subject
    } else if !c.san.is_empty() {
        c.san
    } else {
        "(unknown)".to_owned()
    };
    let issuer = if c.issuer.is_empty() {
        "(self-signed)".to_owned()
    } else {
        c.issuer
    };
    (subject, issuer)
}

struct CertNames {
    subject: String,
    issuer: String,
    san: String,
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

fn parse_cert(der: &[u8]) -> Option<CertNames> {
    let (_, cert, _) = tlv(der)?;
    let (_, tbs, _) = tlv(cert)?;
    let (tag, _, next) = tlv(tbs)?;
    let rest = if tag == 0xA0 { next } else { tbs };
    let (_, _, rest) = tlv(rest)?; // serial
    let (_, _, rest) = tlv(rest)?; // signature algorithm
    let (_, issuer, rest) = tlv(rest)?;
    let (_, _, rest) = tlv(rest)?; // validity
    let (_, subject, rest) = tlv(rest)?;
    let (_, _, mut rest) = tlv(rest)?; // subjectPublicKeyInfo
    let mut san = String::new();
    while let Some((tag, content, next)) = tlv(rest) {
        rest = next;
        if tag == 0xA3 {
            san = san_of(content).unwrap_or_default();
        }
    }
    Some(CertNames {
        subject: name_text(subject),
        issuer: name_text(issuer),
        san,
    })
}

/// `CN=…, O=…` from a `Name` (the first of each; a missing one is left out).
fn name_text(mut name: &[u8]) -> String {
    const CN: [u8; 3] = [0x55, 0x04, 0x03];
    const O: [u8; 3] = [0x55, 0x04, 0x0a];
    let (mut cn, mut o) = (None, None);
    while let Some((_, set, rest)) = tlv(name) {
        name = rest;
        let mut set = set;
        while let Some((_, atv, srest)) = tlv(set) {
            set = srest;
            if let Some((0x06, oid, value)) = tlv(atv)
                && let Some((tag, text, _)) = tlv(value)
            {
                if oid == CN && cn.is_none() {
                    cn = Some(decode_string(tag, text));
                } else if oid == O && o.is_none() {
                    o = Some(decode_string(tag, text));
                }
            }
        }
    }
    let mut parts = Vec::new();
    if let Some(cn) = cn.filter(|s| !s.is_empty()) {
        parts.push(format!("CN={cn}"));
    }
    if let Some(o) = o.filter(|s| !s.is_empty()) {
        parts.push(format!("O={o}"));
    }
    parts.join(", ")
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

/// Node's `subjectaltname`: `DNS:a, IP Address:1.2.3.4, email:x, URI:y`.
fn san_of(exts: &[u8]) -> Option<String> {
    const SAN: [u8; 3] = [0x55, 0x1d, 0x11];
    let (_, mut list, _) = tlv(exts)?;
    while let Some((_, ext, rest)) = tlv(list) {
        list = rest;
        let (_, oid, after) = tlv(ext)?;
        if oid != SAN {
            continue;
        }
        let (t1, v1, rest1) = tlv(after)?;
        // A critical BOOLEAN precedes the OCTET STRING that wraps the names.
        let octet = if t1 == 0x01 { tlv(rest1)?.1 } else { v1 };
        let (_, mut names, _) = tlv(octet)?;
        let mut out = Vec::new();
        while let Some((t, v, rest)) = tlv(names) {
            names = rest;
            match t {
                0x82 => out.push(format!("DNS:{}", String::from_utf8_lossy(v))),
                0x81 => out.push(format!("email:{}", String::from_utf8_lossy(v))),
                0x86 => out.push(format!("URI:{}", String::from_utf8_lossy(v))),
                0x87 if v.len() == 4 => {
                    out.push(format!("IP Address:{}.{}.{}.{}", v[0], v[1], v[2], v[3]))
                }
                0x87 if v.len() == 16 => {
                    let groups: Vec<String> = v
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|c| format!("{:X}", u16::from_be_bytes(*c)))
                        .collect();
                    out.push(format!("IP Address:{}", groups.join(":")));
                }
                _ => {}
            }
        }
        return Some(out.join(", "));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mumble_04_describe_reads_names_from_a_certificate() {
        let mut params = rcgen::CertificateParams::new(vec!["murmur.example".to_owned()]).unwrap();
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, "Murmur");
        params
            .distinguished_name
            .push(rcgen::DnType::OrganizationName, "Example Org");
        let key = rcgen::KeyPair::generate().unwrap();
        let cert = params.self_signed(&key).unwrap();
        let (subject, issuer) = describe(cert.der());
        assert_eq!(subject, "CN=Murmur, O=Example Org");
        assert_eq!(
            issuer, "CN=Murmur, O=Example Org",
            "self-signed: the issuer is the subject"
        );
        let nameless = rcgen::CertificateParams::new(vec!["only-san.example".to_owned()]).unwrap();
        let cert = nameless.self_signed(&key).unwrap();
        let (subject, _) = describe(cert.der());
        assert!(
            subject.contains("DNS:only-san.example") || subject.starts_with("CN="),
            "{subject}"
        );
        assert_eq!(
            describe(b"junk"),
            ("(unknown)".to_owned(), "(self-signed)".to_owned())
        );
    }
}
