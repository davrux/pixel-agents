//! The host side of the arcade and of in-world web pages (wave 4), in the main process: picker,
//! lobby and busy notice, catalog and allow-list, content download with the ZIP-magic check, the
//! save broker, lobby messages, world-keyboard gating, abort-on-close, the cabinet lifecycle
//! (spawning and killing `pixel-webhost`) and the https-only iframe rule.
//!
//! There is NO Cargo dependency on pa-webhost (A2). [`ipc`] duplicates the message types; both
//! sides test against `native/crates/pa-webhost/ipc-fixtures/*.json`.
//!
//! How it is driven (pa-app owns the executing): events go in (`open`, `on_server_msg`,
//! `on_catalog`, `on_allowed`, `on_content`, `poll`), [`Intent`]s come out, and `show` draws the
//! dialogs. Time is a parameter of `poll`, so every timeout is testable under a fake clock.
//!
//! Hidden or minimised window (ARCADE-60): the cabinet is a window of its own process, so the
//! emulator keeps running whatever the main window does; that is the required behaviour for a
//! match (IPXSETUP is lockstep) and permitted for a single-player game. The helper protocol has
//! no pause message, so no deviation is introduced.

mod arcade;
mod content;
pub mod ipc;
mod save;
mod view;
mod webhost;

pub use arcade::{Arcade, CLOSE_GRACE_MS, CONNECT_POLL_MS, Intent};
pub use content::{
    CONTENT_CHUNK_BYTES, ContentError, ContentResult, HelperPath, MAX_CONTENT_BYTES,
    download_content, fetch_allowed, fetch_catalog, fetch_content, game_content_path,
    has_zip_magic, parse_helper_path,
};
pub use save::{
    LoadRequest, SAVE_LOAD_TIMEOUT, SAVE_MAX_BYTES, SaveBroker, put_message, reset_message,
};
pub use view::{DialogView, LobbyView, UiEvent};
pub use webhost::{
    HelperLink, Launcher, ProcessLauncher, WEBHOST_ENV, Waker, Webhost, WebhostHandle, WebhostKind,
    WebhostUnavailable,
};

/// Catalog from the shared parser.
pub use pa_shared::arcade::ArcadeGame;

/// Iframe actions accept https URLs only (HTTP-43). The same rule as the helper's own check
/// (`pa-webhost/src/assets.rs::is_https_url`), so the host never hands it a URL it will refuse:
/// the scheme in any case, something after it, at most 2048 bytes and no controls or spaces.
pub fn is_allowed_iframe_url(url: &str) -> bool {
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
    fn http_43_https_only() {
        assert!(is_allowed_iframe_url("https://example.org/x"));
        assert!(is_allowed_iframe_url("HTTPS://example.org"));
        assert!(!is_allowed_iframe_url("http://example.org"));
        assert!(!is_allowed_iframe_url("javascript:alert(1)"));
        assert!(!is_allowed_iframe_url("https://"));
    }

    #[test]
    fn ipc_fixtures_round_trip_byte_identically() {
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../pa-webhost/ipc-fixtures");
        let mut n = 0;
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            if !name.ends_with(".json") {
                continue;
            }
            let bytes = std::fs::read(&p).unwrap();
            let again = if name.starts_with("host-") {
                serde_json::to_vec(&serde_json::from_slice::<ipc::HostMsg>(&bytes).unwrap())
                    .unwrap()
            } else {
                serde_json::to_vec(&serde_json::from_slice::<ipc::HelperMsg>(&bytes).unwrap())
                    .unwrap()
            };
            assert_eq!(again, bytes, "{name}");
            n += 1;
        }
        assert!(n >= 11);
    }

    #[test]
    fn ipc_round_trip_and_bounds() {
        let m = ipc::HostMsg::Close;
        let f = ipc::encode_frame(&m);
        let (back, n): (ipc::HostMsg, usize) = ipc::decode_frame(&f).unwrap();
        assert_eq!((back, n), (m, f.len()));
        let mut big = (u32::MAX).to_le_bytes().to_vec();
        big.push(b'{');
        assert!(matches!(
            ipc::decode_frame::<ipc::HostMsg>(&big),
            Err(ipc::FrameError::TooLong(_))
        ));
        assert_eq!(
            ipc::decode_frame::<ipc::HostMsg>(&[1, 0]),
            Err(ipc::FrameError::Incomplete)
        );
    }
}
