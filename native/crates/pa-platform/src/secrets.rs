//! Secret storage (SHELL-13, SHELL-14, HTTP-12): the OS secret store through `keyring`
//! (Secret Service over D-Bus on Linux, Keychain on macOS, Credential Manager on Windows).
//!
//! **There is no plaintext fallback, by construction**: this module has no file backend, and when
//! the OS store is not there `set` fails with [`PlatformError::Unavailable`] and the sign-in
//! screen says so (E10). Reads treat every failure as "absent" at the token helpers, never as a
//! half-read secret (E9, E11).
//!
//! **Every call runs on a thread of its own** ([`crate::off_runtime`]). The Linux backend
//! (`zbus-secret-service-keyring-store`) blocks on a runtime of its own for each D-Bus call, and
//! tokio panics when that happens on a thread that is already driving a runtime ("Cannot start a
//! runtime from within a runtime"). The panic lands while the backend holds its process-wide mutex,
//! which poisons it, so every later secret call on ANY thread panics too: the first windowed start
//! died exactly that way, from a read on the I/O runtime. A caller therefore never has to know
//! which thread it is on, and a backend that panics is an unavailable store, not a dead process.

use keyring::Entry;

use crate::identity::KEYRING_SERVICE;
use crate::{PlatformError, Result, SecretStore, off_runtime};

/// The account key under which the bearer token is stored.
pub const TOKEN_KEY: &str = "bearer-token";
/// The most a secret may hold. A token is ~64 bytes; this only bounds what a caller can ask the
/// OS service to store.
pub const MAX_SECRET_LEN: usize = 16 * 1024;

fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 64
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// The OS secret store, keyed `(org.pixelagents.native, <key>)`.
#[derive(Debug, Clone)]
pub struct KeyringSecretStore {
    service: String,
}

impl KeyringSecretStore {
    /// The store of this app.
    pub fn new() -> Self {
        Self::with_service(KEYRING_SERVICE)
    }

    /// A store under another service name (tests use their own so they never touch the real ones).
    pub fn with_service(service: &str) -> Self {
        Self {
            service: service.to_owned(),
        }
    }

    fn entry(&self, key: &str) -> Result<Entry> {
        if !valid_key(key) {
            return Err(PlatformError::Refused(format!("bad secret key {key:?}")));
        }
        Entry::new(&self.service, key).map_err(map_err)
    }
}

impl Default for KeyringSecretStore {
    fn default() -> Self {
        Self::new()
    }
}

fn map_err(e: keyring::Error) -> PlatformError {
    PlatformError::Unavailable(format!("secret store: {e}"))
}

impl SecretStore for KeyringSecretStore {
    fn available(&self) -> bool {
        // An entry that does not exist answers `NoEntry` when the service is up and reachable, and
        // a platform error when it is not (no bus, no Secret Service, locked and refused).
        matches!(
            off_runtime(|| {
                Entry::new(&self.service, "availability-probe").map(|e| e.get_password())
            }),
            Ok(Ok(Ok(_) | Err(keyring::Error::NoEntry)))
        )
    }

    fn get(&self, key: &str) -> Result<Option<String>> {
        off_runtime(|| match self.entry(key)?.get_password() {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(map_err(e)),
        })?
    }

    fn set(&self, key: &str, value: &str) -> Result<()> {
        if value.len() > MAX_SECRET_LEN {
            return Err(PlatformError::Refused("secret too long".into()));
        }
        off_runtime(|| self.entry(key)?.set_password(value).map_err(map_err))?
    }

    fn delete(&self, key: &str) -> Result<()> {
        off_runtime(|| match self.entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(map_err(e)),
        })?
    }
}

/// The bearer token helpers (SHELL-13): every failure on read is "absent" (the user is routed to
/// sign-in), every failure on write is surfaced (the screen stays, E10).
pub mod token {
    use super::{SecretStore, TOKEN_KEY};
    use crate::Result;

    /// Reads the token; `None` for absent, unreadable or an unavailable store.
    pub fn read(store: &dyn SecretStore) -> Option<String> {
        store
            .get(TOKEN_KEY)
            .ok()
            .flatten()
            .filter(|t| !t.is_empty())
    }

    /// Stores the token. Fails when no secret store exists (never downgrades to a file).
    pub fn write(store: &dyn SecretStore, token: &str) -> Result<()> {
        store.set(TOKEN_KEY, token)
    }

    /// Removes the token (`clearToken`); absent is fine.
    pub fn clear(store: &dyn SecretStore) -> Result<()> {
        store.delete(TOKEN_KEY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_13_keys_are_validated_before_the_os_sees_them() {
        let s = KeyringSecretStore::with_service("org.pixelagents.native.test");
        for bad in ["", "a b", "x/y", &"k".repeat(65), "é"] {
            assert!(
                matches!(s.get(bad), Err(PlatformError::Refused(_))),
                "{bad:?}"
            );
        }
        assert!(matches!(
            s.set(TOKEN_KEY, &"v".repeat(MAX_SECRET_LEN + 1)),
            Err(PlatformError::Refused(_))
        ));
    }

    #[test]
    fn shell_13_a_failing_store_reads_as_absent_and_fails_to_write() {
        use crate::null::NullSecretStore;
        let n = NullSecretStore;
        assert_eq!(token::read(&n), None);
        assert!(token::write(&n, "t").is_err());
        assert!(!n.available());
        assert!(token::clear(&n).is_ok());
    }
}
