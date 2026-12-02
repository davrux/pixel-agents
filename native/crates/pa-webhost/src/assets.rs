//! What the custom protocol serves, and how a request path is classified.
//!
//! The page origin is `pixel://localhost/` (`http://pixel.localhost/` on Windows). Everything
//! the helper serves is compiled in, except the EmulatorJS engine, which is not in the repository
//! (`native/scripts/vendor-emulatorjs.sh` downloads it, hash-pinned) and therefore comes from a resources directory.
//! Game bytes never come from here: `/content/<path>` and `/rom/<file>` are questions for the host.

use crate::Kind;

/// Scheme name registered with the webview.
pub const SCHEME: &str = "pixel";

/// The page's origin as the webview reports it.
#[cfg(windows)]
pub const ORIGIN: &str = "http://pixel.localhost";
/// The page's origin as the webview reports it.
#[cfg(not(windows))]
pub const ORIGIN: &str = "pixel://localhost";

/// Longest request path forwarded to the host.
pub const MAX_CONTENT_PATH: usize = 1024;

macro_rules! asset {
    ($path:literal, $mime:literal, $file:literal) => {
        ($path, $mime, include_bytes!($file) as &'static [u8])
    };
}

/// Compiled-in files: (request path, content type, bytes).
pub const ASSETS: &[(&str, &str, &[u8])] = &[
    asset!(
        "/page/core.js",
        "text/javascript; charset=utf-8",
        "../page/core.js"
    ),
    asset!(
        "/page/boot.js",
        "text/javascript; charset=utf-8",
        "../page/boot.js"
    ),
    asset!(
        "/page/cabinet.css",
        "text/css; charset=utf-8",
        "../page/cabinet.css"
    ),
    asset!(
        "/page/iframe.css",
        "text/css; charset=utf-8",
        "../page/iframe.css"
    ),
    asset!(
        "/vendor/fonts/FSPixelSansUnicode-Regular.ttf",
        "font/ttf",
        "../vendor/fonts/FSPixelSansUnicode-Regular.ttf"
    ),
    asset!(
        "/jsdos/js-dos.js",
        "text/javascript; charset=utf-8",
        "../vendor/jsdos/js-dos.js"
    ),
    asset!(
        "/jsdos/js-dos.css",
        "text/css; charset=utf-8",
        "../vendor/jsdos/js-dos.css"
    ),
    asset!(
        "/jsdos/emulators/emulators.js",
        "text/javascript; charset=utf-8",
        "../vendor/jsdos/emulators/emulators.js"
    ),
    asset!(
        "/jsdos/emulators/wdosbox.js",
        "text/javascript; charset=utf-8",
        "../vendor/jsdos/emulators/wdosbox.js"
    ),
    asset!(
        "/jsdos/emulators/wdosbox.wasm",
        "application/wasm",
        "../vendor/jsdos/emulators/wdosbox.wasm"
    ),
    asset!(
        "/jsdos/emulators/webrtcnet.mjs",
        "text/javascript; charset=utf-8",
        "../vendor/jsdos/emulators/webrtcnet.mjs"
    ),
    asset!(
        "/jsdos/emulators/webrtcnet.wasm",
        "application/wasm",
        "../vendor/jsdos/emulators/webrtcnet.wasm"
    ),
    asset!(
        "/jsdos/emulators/wlibzip.js",
        "text/javascript; charset=utf-8",
        "../vendor/jsdos/emulators/wlibzip.js"
    ),
    asset!(
        "/jsdos/emulators/wlibzip.wasm",
        "application/wasm",
        "../vendor/jsdos/emulators/wlibzip.wasm"
    ),
];

/// The two entry pages.
pub const CABINET_HTML: &str = include_str!("../page/cabinet.html");
/// The iframe window's page.
pub const IFRAME_HTML: &str = include_str!("../page/iframe.html");

/// What a request path asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    /// A compiled-in file.
    Asset {
        /// Content type.
        mime: &'static str,
        /// Bytes.
        bytes: &'static [u8],
    },
    /// The entry page for this helper's kind.
    Index(&'static str),
    /// A question for the host: this path, verbatim (percent-encoding and query kept).
    Host(String),
    /// A file of the EmulatorJS resources directory, relative to it.
    Engine(String),
    /// 404.
    NotFound,
    /// 400: a path the helper refuses to forward or open.
    Refused,
}

/// A path is forwardable when it is plain printable ASCII with no way up and no backslash, even
/// percent-encoded: the host maps it to a server URL and must never be handed `..`.
pub fn forwardable(path: &str) -> bool {
    if path.is_empty() || path.len() > MAX_CONTENT_PATH {
        return false;
    }
    if !path.bytes().all(|b| (0x21..0x7f).contains(&b)) {
        return false;
    }
    let lower = path.to_ascii_lowercase();
    if lower.contains('\\')
        || lower.contains("%5c")
        || lower.contains("%2e")
        || lower.contains("%00")
        || lower.contains("%2f%2f")
    {
        return false;
    }
    let bare = path.split(['?', '#']).next().unwrap_or("");
    !bare.split('/').any(|seg| seg == ".." || seg == ".") && !bare.starts_with('/')
}

/// Classifies a request (`path` is the URL path plus query, starting with `/`).
pub fn route(kind: Kind, path_and_query: &str) -> Route {
    let path = path_and_query;
    let bare = path.split(['?', '#']).next().unwrap_or("");
    if bare == "/" || bare == "/index.html" {
        return Route::Index(match kind {
            Kind::Cabinet => CABINET_HTML,
            Kind::Iframe => IFRAME_HTML,
        });
    }
    if let Some(rest) = path.strip_prefix("/content/") {
        return if forwardable(rest) {
            Route::Host(rest.to_owned())
        } else {
            Route::Refused
        };
    }
    if let Some(file) = path.strip_prefix("/rom/") {
        // The core must see the catalog file name; the host serves it under games/.
        let file = file.split(['?', '#']).next().unwrap_or("");
        return if forwardable(file)
            && !file.contains('/')
            && !file.to_ascii_lowercase().contains("%2f")
        {
            Route::Host(format!("games/{file}"))
        } else {
            Route::Refused
        };
    }
    if let Some(rest) = bare.strip_prefix("/emulatorjs/") {
        let ok = !rest.is_empty()
            && rest.len() <= MAX_CONTENT_PATH
            && rest.bytes().all(|b| (0x21..0x7f).contains(&b))
            && !rest.contains('\\')
            && !rest.contains('%')
            && !rest
                .split('/')
                .any(|s| s.is_empty() || s == ".." || s == ".");
        return if ok {
            Route::Engine(rest.to_owned())
        } else {
            Route::Refused
        };
    }
    for (p, mime, bytes) in ASSETS {
        if *p == bare {
            return Route::Asset { mime, bytes };
        }
    }
    Route::NotFound
}

/// Content type by extension, for host-supplied and engine files.
pub fn mime_for(path: &str) -> &'static str {
    let bare = path.split(['?', '#']).next().unwrap_or("");
    let ext = bare.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "html" => "text/html; charset=utf-8",
        "json" => "application/json",
        "wasm" => "application/wasm",
        "data" | "bin" | "zip" | "jsdos" | "7z" | "nes" | "rar" => "application/octet-stream",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "ttf" => "font/ttf",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
}

/// An https URL the iframe window may open: scheme `https://` (any case), something after it, a
/// bounded length, and nothing a URL may not contain (controls, spaces).
pub fn is_https_url(url: &str) -> bool {
    url.len() > "https://".len()
        && url.len() <= 2048
        && url
            .get(..8)
            .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
        && url.bytes().all(|b| b > 0x20 && b != 0x7f)
        && url["https://".len()..]
            .split(['/', '?', '#'])
            .next()
            .is_some_and(|authority| !authority.is_empty() && authority != "@")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_depends_on_kind() {
        assert!(matches!(route(Kind::Cabinet, "/"), Route::Index(h) if h.contains("pa-arc")));
        assert!(
            matches!(route(Kind::Iframe, "/index.html"), Route::Index(h) if h.contains("pa-iframe-panel"))
        );
    }

    #[test]
    fn content_paths_are_forwarded_verbatim() {
        assert_eq!(
            route(Kind::Cabinet, "/content/games/doom.jsdos"),
            Route::Host("games/doom.jsdos".into())
        );
        assert_eq!(
            route(Kind::Cabinet, "/content/games/a%20b.jsdos?v=f887b717d2"),
            Route::Host("games/a%20b.jsdos?v=f887b717d2".into())
        );
        assert_eq!(
            route(Kind::Cabinet, "/content/saves/doom"),
            Route::Host("saves/doom".into())
        );
    }

    #[test]
    fn rom_urls_end_in_the_file_name_and_map_to_games() {
        assert_eq!(
            route(Kind::Cabinet, "/rom/arkgcbla.zip"),
            Route::Host("games/arkgcbla.zip".into())
        );
        assert_eq!(route(Kind::Cabinet, "/rom/a/b"), Route::Refused);
        assert_eq!(route(Kind::Cabinet, "/rom/..%2fx"), Route::Refused);
    }

    #[test]
    fn traversal_is_refused_even_encoded() {
        for p in [
            "/content/../etc/passwd",
            "/content/games/../x",
            "/content/%2e%2e/x",
            "/content/games%5cx",
            "/content/games\\x",
            "/content//abs",
            "/content/",
            "/content/a\nb",
            "/content/a b",
        ] {
            assert_eq!(route(Kind::Cabinet, p), Route::Refused, "{p}");
        }
        let long = format!("/content/{}", "a".repeat(MAX_CONTENT_PATH + 1));
        assert_eq!(route(Kind::Cabinet, &long), Route::Refused);
        for p in [
            "/emulatorjs/../x",
            "/emulatorjs/data/../../x",
            "/emulatorjs/%2e%2e/x",
            "/emulatorjs/",
            "/emulatorjs//x",
        ] {
            assert_eq!(route(Kind::Cabinet, p), Route::Refused, "{p}");
        }
        assert_eq!(
            route(Kind::Cabinet, "/emulatorjs/data/loader.js"),
            Route::Engine("data/loader.js".into())
        );
    }

    #[test]
    fn compiled_in_files_resolve_with_the_right_types() {
        match route(Kind::Cabinet, "/jsdos/emulators/wdosbox.wasm") {
            Route::Asset { mime, bytes } => {
                assert_eq!(mime, "application/wasm");
                assert_eq!(&bytes[..4], b"\0asm");
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            route(Kind::Cabinet, "/jsdos/js-dos.js"),
            Route::Asset { .. }
        ));
        assert_eq!(route(Kind::Cabinet, "/nope"), Route::NotFound);
        assert_eq!(
            route(Kind::Cabinet, "/jsdos/emulators/unknown.wasm"),
            Route::NotFound
        );
    }

    #[test]
    fn https_rule() {
        assert!(is_https_url("https://example.org/page"));
        assert!(is_https_url("HTTPS://example.org"));
        for bad in [
            "http://example.org",
            "https://",
            "https:///x",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "https://exa mple.org",
            "https://example.org/\n",
            "//example.org",
            "",
            "ftp://x",
        ] {
            assert!(!is_https_url(bad), "{bad}");
        }
        assert!(!is_https_url(&format!(
            "https://e.org/{}",
            "a".repeat(2100)
        )));
    }

    #[test]
    fn mime_by_extension() {
        assert_eq!(mime_for("games/doom.jsdos?v=1"), "application/octet-stream");
        assert_eq!(mime_for("x.WASM"), "application/wasm");
    }
}
