//! The one TLS configuration (D15, D16, SHELL-60): a single `rustls::ClientConfig` on aws-lc-rs
//! with the TOFU verifier, built once at start-up and handed to every client that makes a TLS
//! connection (reqwest, the room's WebSocket, Mumble's tokio-rustls, LiveKit's transports,
//! matrix-sdk). A second verifier anywhere is a way to accept a certificate here that another path
//! refuses, which is why this is the only place one is made.
//!
//! The trust list is loaded BEFORE the config exists (shell.md 4.1 step 6: "load trusted certs,
//! then install the verify proc, so the first connection is already intercepted"), and an accept
//! made in the dialog is visible to the very next handshake without rebuilding anything.

use std::path::Path;
use std::sync::Arc;

use pa_net::tls::{TrustHandle, tofu_client_config_for};

/// The file of accepted fingerprints inside the data directory (shell.md 5.1).
pub const TRUST_FILE: &str = "trusted-certs.json";

/// The configuration and the live list behind it.
#[derive(Clone)]
pub struct Tls {
    /// The config every client takes.
    pub config: Arc<rustls::ClientConfig>,
    /// The accepted fingerprints; `accept` persists and takes effect at once.
    pub trust: TrustHandle,
}

/// Loads the trust list from `dir` and builds the config over it.
pub fn open(dir: &Path) -> Tls {
    let trust = TrustHandle::open(&dir.join(TRUST_FILE));
    Tls {
        config: tofu_client_config_for(&trust),
        trust,
    }
}

/// A config over an empty, unpersisted list (`--smoke`, tests).
pub fn ephemeral() -> Tls {
    let trust = TrustHandle::default();
    Tls {
        config: tofu_client_config_for(&trust),
        trust,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pa_net::tls::TrustPrompt;
    use pa_shell::{Begin, TrustPrompts};

    fn prompt() -> TrustPrompt {
        TrustPrompt {
            host: "world.example".into(),
            fingerprint: "sha256/AAAA".into(),
            reason: "self-signed".into(),
            subject: "world".into(),
            issuer: "world".into(),
        }
    }

    #[test]
    fn shell_60_the_list_loads_before_the_config_and_an_accept_is_live_and_persisted() {
        let dir = std::env::temp_dir().join(format!("pa-app-tls-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let first = open(&dir);
        assert!(!first.trust.is_trusted("world.example", "sha256/AAAA"));
        // The accept takes effect for connections made AFTER it, with the same config object.
        let cfg_before = Arc::as_ptr(&first.config);
        assert!(first.trust.accept("world.example", "sha256/AAAA"));
        assert!(first.trust.is_trusted("world.example", "sha256/AAAA"));
        assert_eq!(
            Arc::as_ptr(&first.config),
            cfg_before,
            "nothing was rebuilt"
        );
        // And it is on disk: the next start loads it before building the config (shell.md 4.1).
        let second = open(&dir);
        assert!(second.trust.is_trusted("world.example", "sha256/AAAA"));
        assert!(dir.join(TRUST_FILE).is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shell_60_a_declined_certificate_is_not_remembered_and_the_next_connection_asks_again() {
        let t = ephemeral();
        let mut prompts = TrustPrompts::default();
        let p = prompt();
        assert!(matches!(
            prompts.begin(&t.trust, p.clone(), "server"),
            Begin::Show(_)
        ));
        // The same certificate meanwhile shares the one dialog.
        assert!(matches!(
            prompts.begin(&t.trust, p.clone(), "server"),
            Begin::Joined
        ));
        prompts.settle(&t.trust, &p, false);
        assert!(
            !t.trust.is_trusted(&p.host, &p.fingerprint),
            "no negative cache and no positive entry"
        );
        assert!(
            matches!(prompts.begin(&t.trust, p.clone(), "server"), Begin::Show(_)),
            "asks again"
        );
        prompts.settle(&t.trust, &p, true);
        assert!(matches!(
            prompts.begin(&t.trust, p, "server"),
            Begin::AlreadyTrusted
        ));
    }
}
