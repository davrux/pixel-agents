//! Game content: the catalog and allow-list fetches (ARCADE-03, 04), the authenticated download
//! with the ZIP-magic check (ARCADE-17..20), and the rules for which of the helper's content
//! requests this host answers and with what.

use pa_net::{Http, NetError, encode_uri_component, routes};
use pa_shared::arcade::{ArcadeGame, Emulator, parse_catalog};
use serde_json::Value;

/// Distinct content failures (each has its own message in arcade.md).
#[derive(Debug, thiserror::Error)]
pub enum ContentError {
    /// Network or HTTP failure.
    #[error(transparent)]
    Net(#[from] NetError),
    /// The body is not a ZIP (does not begin with `PK`).
    #[error("not a game bundle")]
    NotZip,
}

/// The largest body the host will hand to a helper. Bigger answers 413 (a game file the server
/// ships is some tens of megabytes at most; this bounds the helper's memory, which holds the
/// joined body).
pub const MAX_CONTENT_BYTES: usize = 128 * 1024 * 1024;

/// Raw bytes per `Content` frame: a multiple of three so every chunk but the last encodes without
/// padding, and small enough that its base64 plus the JSON around it stays under the 16 MiB frame.
pub const CONTENT_CHUNK_BYTES: usize = 6 * 1024 * 1024;

/// A js-dos bundle is a ZIP: it starts with `PK` (any of the local-file, empty-archive or spanned
/// signatures).
pub fn has_zip_magic(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK")
}

/// `.jsdos` in the file part of a content path (query ignored, case-insensitive).
pub fn is_jsdos_path(path: &str) -> bool {
    let file = path.split(['?', '#']).next().unwrap_or(path);
    file.to_ascii_lowercase().ends_with(".jsdos")
}

/// The server path of a game file: `/arcade/content/<encodeURIComponent(file)>` plus
/// `?v=<encodeURIComponent(version)>` when the catalog entry has a version (ARCADE-17).
pub fn game_content_path(game: &ArcadeGame) -> String {
    let mut p = format!("/arcade/content/{}", encode_uri_component(&game.file));
    if let Some(v) = &game.version {
        p.push_str("?v=");
        p.push_str(&encode_uri_component(v));
    }
    p
}

/// Downloads game content with the bearer and checks the ZIP magic of `.jsdos` files (run by
/// pa-app on [`crate::Intent::FetchContent`]). A 401 is `NetError::Unauthorized` ("sign in
/// required"), any other failure a `Status` ("not installed"), a 2xx that is not a bundle
/// [`ContentError::NotZip`] ("server outdated", DEV-WH1).
pub async fn download_content(http: &Http, path: &str) -> Result<Vec<u8>, ContentError> {
    let body = routes::arcade::content(http, path).await?;
    if is_jsdos_path(path) && !has_zip_magic(&body) {
        return Err(ContentError::NotZip);
    }
    Ok(body)
}

/// The outcome of a content fetch as the helper is told it: an HTTP-like status and a body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentResult {
    /// Status handed to the page.
    pub status: u16,
    /// Body (empty on failure).
    pub body: Vec<u8>,
}

impl ContentResult {
    /// A bodyless answer.
    pub fn status(status: u16) -> ContentResult {
        ContentResult {
            status,
            body: Vec::new(),
        }
    }

    /// A 200 with a body.
    pub fn ok(body: Vec<u8>) -> ContentResult {
        ContentResult { status: 200, body }
    }
}

/// Runs a fetch the way the helper expects it answered: a 401 stays 401, a transport failure is
/// 502, any other refusal keeps its status, and a 2xx `.jsdos` that is not a bundle is passed on
/// as a 200 with its first bytes only, so the helper's own check says "server outdated" without
/// the host carrying a login page across the socket.
pub async fn fetch_content(http: &Http, path: &str) -> ContentResult {
    match routes::arcade::content(http, path).await {
        Ok(mut body) => {
            if is_jsdos_path(path) && !has_zip_magic(&body) {
                body.truncate(NOT_A_BUNDLE_SAMPLE);
            }
            ContentResult::ok(body)
        }
        Err(NetError::Unauthorized) => ContentResult::status(401),
        Err(NetError::Status { status, .. }) => {
            ContentResult::status(if (400..600).contains(&status) {
                status
            } else {
                502
            })
        }
        Err(_) => ContentResult::status(502),
    }
}

/// How much of a non-bundle answer is handed to the helper.
const NOT_A_BUNDLE_SAMPLE: usize = 4096;

/// `GET /arcade/catalog`, parsed. Fetched once per run: the answer to the FIRST attempt is kept,
/// and a failure is kept as the empty list (ARCADE-47, an oracle quirk that stays, 6.1).
pub async fn fetch_catalog(http: &Http) -> Vec<ArcadeGame> {
    match routes::arcade::catalog(http).await {
        Ok(v) => parse_catalog(v.get("games").unwrap_or(&Value::Null)),
        Err(_) => Vec::new(),
    }
}

/// `GET /arcade/allowed-games`, never cached; any failure is `None` = no restriction (fail open).
pub async fn fetch_allowed(http: &Http, zone: &str, cabinet: &str) -> Option<Vec<String>> {
    routes::arcade::allowed_games(http, zone, cabinet)
        .await
        .ok()
}

/// How the helper asked for something, once checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HelperPath {
    /// `games/<file>[?v=<version>]`: the remainder after `games/`, verbatim.
    Game(String),
    /// `saves/<game id>`: the decoded id.
    Save(String),
}

/// Percent-decodes a path component; `None` for malformed escapes or invalid UTF-8.
pub fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(h, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Parses and bounds a helper content path. The helper already refuses `..`, `%2e`, backslashes
/// and anything over 1 KiB; this repeats the check because a path ends up in an HTTP request
/// carrying the bearer and the page is third-party code.
pub fn parse_helper_path(path: &str) -> Option<HelperPath> {
    if path.len() > 1024 || path.contains('\\') || path.contains('\0') {
        return None;
    }
    let lower = path.to_ascii_lowercase();
    if lower.contains("%2e") || lower.contains("%2f") || lower.contains("%5c") {
        return None;
    }
    if path.split(['/', '?']).any(|seg| seg == "..") {
        return None;
    }
    if let Some(rest) = path.strip_prefix("games/") {
        let (file, query) = match rest.split_once('?') {
            Some((f, q)) => (f, Some(q)),
            None => (rest, None),
        };
        if file.is_empty() || file.contains('/') || query.is_some_and(|q| q.len() > 128) {
            return None;
        }
        return Some(HelperPath::Game(rest.to_owned()));
    }
    if let Some(id) = path.strip_prefix("saves/") {
        if id.is_empty() || id.contains(['/', '?']) {
            return None;
        }
        return percent_decode(id).map(HelperPath::Save);
    }
    None
}

/// Whether a `games/<rest>` request names the file of THIS cabinet's game (the page may only read
/// the game it was opened for). EmulatorJS asks for the plain file name, js-dos for the
/// `encodeURIComponent` form; both decode to `game.file`.
pub fn names_game_file(rest: &str, game: &ArcadeGame) -> bool {
    let file = rest.split('?').next().unwrap_or(rest);
    percent_decode(file).is_some_and(|f| f == game.file)
}

/// Whether a game saves (js-dos only, ARCADE-29).
pub fn saves(game: &ArcadeGame) -> bool {
    game.emulator == Emulator::Jsdos
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(file: &str, version: Option<&str>) -> ArcadeGame {
        ArcadeGame {
            id: "keen".into(),
            file: file.into(),
            emulator: Emulator::Jsdos,
            title: "Keen".into(),
            blurb: String::new(),
            version: version.map(str::to_owned),
            multiplayer: false,
            max_players: 1,
            core: None,
        }
    }

    #[test]
    fn content_path_arcade_17() {
        assert_eq!(
            game_content_path(&game("keen.jsdos", None)),
            "/arcade/content/keen.jsdos"
        );
        assert_eq!(
            game_content_path(&game("a b/é.jsdos", Some("v 1&2"))),
            "/arcade/content/a%20b%2F%C3%A9.jsdos?v=v%201%262"
        );
    }

    #[test]
    fn zip_magic_and_extension() {
        assert!(has_zip_magic(b"PK\x03\x04rest"));
        assert!(!has_zip_magic(b"<html>"));
        assert!(has_zip_magic(b"PK\x05\x06"));
        assert!(has_zip_magic(b"PK\x07\x08"));
        assert!(has_zip_magic(b"PK"));
        assert!(!has_zip_magic(b"P"));
        assert!(!has_zip_magic(b"pk\x03\x04"));
        assert!(is_jsdos_path("/arcade/content/Keen.JSDOS?v=1"));
        assert!(!is_jsdos_path("/arcade/content/nova.nes"));
    }

    #[test]
    fn helper_paths_are_bounded() {
        assert_eq!(
            parse_helper_path("games/keen.jsdos?v=ab"),
            Some(HelperPath::Game("keen.jsdos?v=ab".into()))
        );
        assert_eq!(
            parse_helper_path("saves/keen"),
            Some(HelperPath::Save("keen".into()))
        );
        for bad in [
            "games/../etc",
            "games/%2e%2e/x",
            "games/a\\b",
            "games/a/b",
            "games/",
            "saves/",
            "saves/a/b",
            "other/x",
            "/games/x",
            "saves/%zz",
        ] {
            assert_eq!(parse_helper_path(bad), None, "{bad}");
        }
        assert_eq!(
            parse_helper_path(&format!("games/{}", "a".repeat(1100))),
            None
        );
        assert_eq!(
            parse_helper_path(&format!("games/a?v={}", "b".repeat(200))),
            None
        );
    }

    #[test]
    fn only_the_cabinets_own_file_is_served() {
        let g = game("my game.jsdos", None);
        assert!(names_game_file("my%20game.jsdos?v=1", &g));
        assert!(names_game_file("my game.jsdos", &g));
        assert!(!names_game_file("other.jsdos", &g));
        assert!(!names_game_file("%zz", &g));
    }

    #[test]
    fn a_chunk_fits_one_frame_after_base64() {
        const { assert!(CONTENT_CHUNK_BYTES.is_multiple_of(3)) };
        const { assert!(CONTENT_CHUNK_BYTES / 3 * 4 + 4096 < crate::ipc::MAX_FRAME) };
        // The shipped duke3d.jsdos (13 MB) is within what the host hands over.
        const { assert!(MAX_CONTENT_BYTES > 13_000_000) };
    }
}
