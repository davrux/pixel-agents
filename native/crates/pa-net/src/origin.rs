//! HTTP-01, WIRE-01: the one configured server origin, and everything derived from it.

use crate::NetError;

/// The text the connection screen shows for an address that is no http(s) URL with a host.
pub const INVALID_ORIGIN_MESSAGE: &str = "Enter a valid http(s) server URL";

/// A normalised server origin: scheme, host and port only, default ports elided.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Origin(pub url::Url);

impl Origin {
    /// `normalizeServerOrigin` (`connection.ts:32-44`): trim, WHATWG parse (no scheme guessing),
    /// scheme exactly `http:` or `https:`, a non-empty host, and the result is `url.origin`:
    /// path, query, fragment and embedded credentials are dropped.
    pub fn parse(input: &str) -> Result<Origin, NetError> {
        let bad = || NetError::BadOrigin(INVALID_ORIGIN_MESSAGE.to_owned());
        let trimmed = pa_shared::js::trim(input);
        if trimmed.is_empty() {
            return Err(bad());
        }
        let parsed = url::Url::parse(trimmed).map_err(|_| bad())?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(bad());
        }
        if parsed.host_str().is_none_or(str::is_empty) {
            return Err(bad());
        }
        let origin = parsed.origin().ascii_serialization();
        url::Url::parse(&origin).map(Origin).map_err(|_| bad())
    }

    /// `https://host[:port]`, no trailing slash: what `pixel-config.json` stores.
    pub fn as_str(&self) -> String {
        self.0.origin().ascii_serialization()
    }

    /// Whether the origin is `https`.
    pub fn is_secure(&self) -> bool {
        self.0.scheme() == "https"
    }

    /// The host without port (IPv6 without brackets): the key of the trust store.
    pub fn host(&self) -> String {
        match self.0.host() {
            Some(url::Host::Domain(d)) => d.to_owned(),
            Some(url::Host::Ipv4(a)) => a.to_string(),
            Some(url::Host::Ipv6(a)) => a.to_string(),
            None => String::new(),
        }
    }

    /// `join` of `room.ts:43`: an `http(s)://` argument is used verbatim, otherwise the path is
    /// appended to the origin with a `/` when it has none.
    pub fn join(&self, path: &str) -> String {
        join_origin(&self.as_str(), path)
    }

    /// `endpoint()` of `room.ts:18`: the origin with the leading `http` replaced by `ws`.
    pub fn ws_base(&self) -> String {
        let o = self.as_str();
        format!("ws{}", &o[4..])
    }
}

/// The join rule, on a string origin (the fixture `join_url.json` pins it).
pub fn join_origin(origin: &str, path: &str) -> String {
    if is_absolute_http(path) {
        return path.to_owned();
    }
    let slash = if path.starts_with('/') { "" } else { "/" };
    format!("{origin}{slash}{path}")
}

/// `/^https?:\/\//` of `serverFetch`: case-sensitive.
fn is_absolute_http(s: &str) -> bool {
    s.starts_with("http://") || s.starts_with("https://")
}

/// The login-id rule shared by the client (`signin.ts:76`) and the server (`userStore.ts:61`):
/// trim, lower-case (full Unicode mapping), drop everything outside `0x21..=0x7e`, keep 32.
pub fn normalize_login_id(raw: &str) -> String {
    pa_shared::js::trim(raw)
        .to_lowercase()
        .chars()
        .filter(|c| ('\u{21}'..='\u{7e}').contains(c))
        .take(32)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_01_origin_is_reduced_to_scheme_host_port() {
        let o = Origin::parse("  HTTPS://X.COM:443/a?b#c ").unwrap();
        assert_eq!(o.as_str(), "https://x.com");
        let o = Origin::parse("http://u:p@h:80").unwrap();
        assert_eq!(o.as_str(), "http://h");
        assert_eq!(
            Origin::parse("http://[::1]:2567/").unwrap().as_str(),
            "http://[::1]:2567"
        );
        assert_eq!(Origin::parse("http://[::1]:2567/").unwrap().host(), "::1");
    }

    #[test]
    fn http_01_what_is_refused() {
        for bad in [
            "",
            "   ",
            "server.example.com",
            "ftp://h",
            "javascript:alert(1)",
            "file:///x",
            "http://",
        ] {
            let e = Origin::parse(bad).unwrap_err();
            assert_eq!(e.to_string(), INVALID_ORIGIN_MESSAGE, "{bad:?}");
        }
    }

    #[test]
    fn wire_01_the_websocket_base_swaps_http_for_ws() {
        assert_eq!(Origin::parse("https://h:9").unwrap().ws_base(), "wss://h:9");
        assert_eq!(
            Origin::parse("http://h:2567").unwrap().ws_base(),
            "ws://h:2567"
        );
    }

    #[test]
    fn join_is_verbatim_for_absolute_urls() {
        let o = Origin::parse("https://h").unwrap();
        assert_eq!(o.join("/a"), "https://h/a");
        assert_eq!(o.join("a"), "https://h/a");
        assert_eq!(o.join("https://other/x"), "https://other/x");
        assert_eq!(o.join("HTTP://x"), "https://h/HTTP://x");
    }

    #[test]
    fn http_05_login_id() {
        assert_eq!(normalize_login_id("  Eric\u{00A0}"), "eric");
        assert_eq!(normalize_login_id("ABC DEF"), "abcdef");
        assert_eq!(normalize_login_id("\u{212A}ate"), "kate");
        assert_eq!(normalize_login_id(&"a".repeat(40)).len(), 32);
        assert_eq!(normalize_login_id("İ"), "i");
    }
}
