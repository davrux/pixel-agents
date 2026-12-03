//! The `trusted-certs.json` store the Mumble socket pins leaf certificates against.
//!
//! Ported from `native/crates/pa-net/src/tls.rs` (`TrustPrompt`, `TrustStore`, `TrustHandle`,
//! `fingerprint`). The rustls verifier and HTTP half of that module stayed behind: the Mumble
//! socket builds its own `ClientConfig` (see [`crate::dial`]) and only needs the store.
//!
//! What changed in the port: persistence is pluggable. The native client always wrote a file; here
//! a [`TrustHandle`] writes through a [`TrustPersist`], so the embedding application decides where
//! accepted fingerprints live ([`FileTrustPersist`] keeps the old file behaviour).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use base64::Engine as _;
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
            Value::Array(items) => items.into_iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect(),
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

    /// Persists, atomically (temp file in the same directory, then rename).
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
        self.hosts.get(host).is_some_and(|v| v.iter().any(|f| f == fingerprint))
    }
}

/// Where accepted fingerprints are written. The embedding application implements this for its own
/// storage (a file, a settings database, a keychain item); [`FileTrustPersist`] is the native
/// client's `trusted-certs.json`.
pub trait TrustPersist: Send + Sync {
    /// Writes the whole store after an accept. An error is logged by nobody and reported as `false`
    /// from [`TrustHandle::accept`]: trust still holds for this session.
    fn save(&self, store: &TrustStore) -> std::io::Result<()>;
}

/// [`TrustPersist`] over a JSON file (`trusted-certs.json`, written atomically).
#[derive(Debug, Clone)]
pub struct FileTrustPersist(pub PathBuf);

impl TrustPersist for FileTrustPersist {
    fn save(&self, store: &TrustStore) -> std::io::Result<()> {
        store.save(&self.0)
    }
}

/// A live, shared trust store: every connection sees an accept the moment it is made.
#[derive(Clone, Default)]
pub struct TrustHandle {
    inner: Arc<RwLock<TrustStore>>,
    persist: Option<Arc<dyn TrustPersist>>,
}

impl std::fmt::Debug for TrustHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrustHandle")
            .field("store", &self.snapshot())
            .field("persisted", &self.persist.is_some())
            .finish()
    }
}

impl TrustHandle {
    /// A handle over `store`, written through `persist` after every [`accept`](Self::accept) when
    /// given (`None` keeps accepts in memory only).
    pub fn new(store: TrustStore, persist: Option<Arc<dyn TrustPersist>>) -> TrustHandle {
        TrustHandle {
            inner: Arc::new(RwLock::new(store)),
            persist,
        }
    }

    /// Loads `path` and keeps writing it (the native client's behaviour).
    pub fn open(path: &Path) -> TrustHandle {
        TrustHandle::new(
            TrustStore::load(path),
            Some(Arc::new(FileTrustPersist(path.to_path_buf()))),
        )
    }

    /// Whether `fingerprint` was accepted for `host`.
    pub fn is_trusted(&self, host: &str, fingerprint: &str) -> bool {
        self.inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_trusted(host, fingerprint)
    }

    /// Remembers an accept and persists it; a write failure is swallowed ("trust still holds for
    /// this session") and reported as `false`.
    pub fn accept(&self, host: &str, fingerprint: &str) -> bool {
        let mut g = self.inner.write().unwrap_or_else(std::sync::PoisonError::into_inner);
        g.accept(host, fingerprint);
        match &self.persist {
            Some(p) => p.save(&g).is_ok(),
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
    format!("sha256/{}", base64::engine::general_purpose::STANDARD.encode(digest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_quirks_and_round_trip() {
        let s = TrustStore::parse(r#"{"a":["x","x",1],"b":"no","c":null}"#);
        assert_eq!(s.hosts.get("a"), Some(&vec!["x".to_owned()]));
        assert!(!s.hosts.contains_key("b"));
        assert!(TrustStore::parse("[[\"sha256/x\"]]").is_trusted("0", "sha256/x"));
        assert_eq!(TrustStore::parse("{").hosts.len(), 0);
        assert_eq!(TrustStore::parse(&s.to_json()), s);
    }

    #[test]
    fn handle_writes_through_persist() {
        struct Count(std::sync::Mutex<Vec<TrustStore>>);
        impl TrustPersist for Count {
            fn save(&self, store: &TrustStore) -> std::io::Result<()> {
                self.0.lock().unwrap().push(store.clone());
                Ok(())
            }
        }
        let p = Arc::new(Count(Default::default()));
        let h = TrustHandle::new(TrustStore::default(), Some(p.clone()));
        assert!(h.accept("host", "sha256/a"));
        assert!(h.is_trusted("host", "sha256/a"));
        assert_eq!(p.0.lock().unwrap().len(), 1);
    }
}
