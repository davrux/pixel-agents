//! The error type of the network core.

use crate::tls::TrustPrompt;

/// Network errors.
#[derive(Debug, thiserror::Error)]
pub enum NetError {
    /// The certificate is not trusted; the user must decide (TOFU dialog).
    #[error("certificate not trusted for {}", .0.host)]
    Trust(TrustPrompt),
    /// HTTP status with the server's reason, verbatim (`body.error` when the body carried one,
    /// else empty).
    #[error("HTTP {status}: {reason}")]
    Status {
        /// Status code.
        status: u16,
        /// Server-provided reason, verbatim.
        reason: String,
    },
    /// 401.
    #[error("unauthorized")]
    Unauthorized,
    /// Timeout (join path 30 s, DEV-22; loading fetch 30 s, DEV-03).
    #[error("timed out: {0}")]
    Timeout(&'static str),
    /// Transport (DNS, refused, TLS, reset); the text is the underlying error chain.
    #[error("network: {0}")]
    Transport(String),
    /// Bad server origin; the text is the message the connection screen shows.
    #[error("{0}")]
    BadOrigin(String),
}

impl NetError {
    /// The text a UI shows for "the request threw": the underlying message, or the fallback the
    /// caller names (`'could not reach the server'` for art saves, `'That did not work.'` for the
    /// television dialog).
    pub fn message_or(&self, fallback: &str) -> String {
        let text = match self {
            NetError::Transport(m) => m.clone(),
            NetError::Status { reason, .. } => reason.clone(),
            NetError::Timeout(what) => format!("timed out: {what}"),
            NetError::Unauthorized => "unauthorized".to_owned(),
            NetError::Trust(p) => format!("certificate not trusted for {}", p.host),
            NetError::BadOrigin(m) => m.clone(),
        };
        if text.is_empty() {
            fallback.to_owned()
        } else {
            text
        }
    }

    /// The pending trust decision when the failure was an untrusted certificate.
    pub fn trust_prompt(&self) -> Option<&TrustPrompt> {
        match self {
            NetError::Trust(p) => Some(p),
            _ => None,
        }
    }
}

/// Converts a reqwest failure: a timeout, an untrusted certificate (found anywhere in the cause
/// chain, see [`crate::tls::trust_prompt_in`]), or a transport error with the whole chain as text.
pub(crate) fn from_reqwest(e: &reqwest::Error) -> NetError {
    if let Some(p) = crate::tls::trust_prompt_in(e) {
        return NetError::Trust(p);
    }
    if e.is_timeout() {
        return NetError::Timeout("request");
    }
    NetError::Transport(chain_text(e))
}

/// `a: b: c` over an error and its sources (reqwest's own Display says only "error sending
/// request", which is no use to a person).
pub(crate) fn chain_text(e: &(dyn std::error::Error + 'static)) -> String {
    let mut out = e.to_string();
    let mut cur = e.source();
    while let Some(c) = cur {
        let s = c.to_string();
        if !out.contains(&s) {
            out.push_str(": ");
            out.push_str(&s);
        }
        cur = c.source();
    }
    out
}
