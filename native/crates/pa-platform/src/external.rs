//! External links (HTTP-33): only `http:` and `https:` URLs reach the system browser, everything
//! else is ignored (`openExternalIfWeb`, `desktop/src/main.ts:506-512`).

use std::process::{Command, Stdio};

use url::Url;

use crate::{PlatformError, Result};

/// The URL as the opener should receive it (WHATWG-normalised), or `None` when it is not a plain
/// http(s) URL. `file:`, `javascript:`, `mailto:`, relative and unparsable inputs are all `None`.
pub fn validate_external_url(raw: &str) -> Option<String> {
    let u = Url::parse(raw).ok()?;
    matches!(u.scheme(), "http" | "https").then(|| u.to_string())
}

/// Opens an http/https URL in the system browser; anything else is refused with
/// [`PlatformError::Refused`] (callers ignore it, as the TypeScript does).
pub fn open_external(url: &str) -> Result<()> {
    open_external_with(url, spawn_opener)
}

/// [`open_external`] with an explicit opener (tests).
pub fn open_external_with(url: &str, opener: impl FnOnce(&str) -> Result<()>) -> Result<()> {
    let href = validate_external_url(url)
        .ok_or_else(|| PlatformError::Refused(format!("not http(s): {url}")))?;
    opener(&href)
}

fn spawn_opener(href: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = Command::new("open");
        c.arg(href);
        c
    };
    #[cfg(windows)]
    let mut cmd = {
        // Not `cmd /c start`: the URL would be parsed by cmd.exe's quoting rules.
        let mut c = Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler").arg(href);
        c
    };
    #[cfg(not(any(target_os = "macos", windows)))]
    let mut cmd = {
        let mut c = Command::new("xdg-open");
        c.arg(href);
        c
    };
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| PlatformError::Unavailable(format!("no URL opener: {e}")))?;
    // Reap it without blocking the caller.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn http_33_only_http_and_https_are_opened() {
        for ok in [
            "http://a.example/x?y=1#z",
            "https://a.example",
            "HTTPS://A.example/",
            "  https://a.example/ ",
            "https://a.example/a b",
        ] {
            assert!(validate_external_url(ok).is_some(), "{ok}");
        }
        for no in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "mailto:a@b.c",
            "ftp://h/",
            "data:text/html,x",
            "app://bundle/index.html",
            "//h/x",
            "/relative",
            "not a url",
            "",
            "-oProxyCommand=x",
            "xdg-open://x",
            "http//missing-colon",
        ] {
            assert_eq!(validate_external_url(no), None, "{no}");
        }
    }

    #[test]
    fn http_33_the_opener_gets_the_normalised_url_and_refusals_never_reach_it() {
        let seen = RefCell::new(Vec::new());
        let r = open_external_with("  HTTPS://Example.COM/a b ", |u| {
            seen.borrow_mut().push(u.to_owned());
            Ok(())
        });
        assert!(r.is_ok());
        assert_eq!(*seen.borrow(), ["https://example.com/a%20b"]);
        let r = open_external_with("javascript:alert(1)", |_| panic!("must not open"));
        assert!(matches!(r, Err(PlatformError::Refused(_))));
        assert!(open_external("file:///x").is_err());
    }
}
