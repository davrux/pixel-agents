//! One ROM, downloaded once.
//!
//! EmulatorJS needs a URL that ends in the catalog file name (FBNeo picks its romset from it), so
//! the page cannot hand it a `blob:` URL. The page therefore asks `HEAD /rom/<file>` first (status
//! for the overlay: signed out, not installed) and EmulatorJS then asks `GET /rom/<file>` itself.
//! Both used to go to the host and download the whole file twice; now the probe's answer is kept
//! here and the next `GET` of the same file takes it. One entry, size-capped, and only ever a
//! shortcut: a miss falls back to asking the host, so correctness never depends on it.

use std::sync::Mutex;

/// Largest ROM kept (the same cap as one `Content` answer).
pub const MAX_BYTES: usize = 256 * 1024 * 1024;

/// The single entry.
#[derive(Debug, Default)]
pub struct RomCache {
    entry: Option<(String, u16, Vec<u8>)>,
}

impl RomCache {
    /// Remembers a successful answer for `path` (replacing any other). Anything that is not a
    /// non-empty 2xx, or is over [`MAX_BYTES`], is not kept and drops the previous entry.
    pub fn keep(&mut self, path: &str, status: u16, body: Vec<u8>) -> bool {
        self.entry = None;
        if !(200..300).contains(&status) || body.is_empty() || body.len() > MAX_BYTES {
            return false;
        }
        self.entry = Some((path.to_owned(), status, body));
        true
    }

    /// The status of the kept answer for `path`, without consuming it (a `HEAD`).
    pub fn status_of(&self, path: &str) -> Option<u16> {
        self.entry.as_ref().filter(|e| e.0 == path).map(|e| e.1)
    }

    /// Hands out the kept answer for `path`; the entry is gone afterwards.
    pub fn take(&mut self, path: &str) -> Option<(u16, Vec<u8>)> {
        if self.entry.as_ref().is_some_and(|e| e.0 == path) {
            self.entry.take().map(|e| (e.1, e.2))
        } else {
            None
        }
    }

    /// Forgets everything (the cabinet closed or another opened).
    pub fn clear(&mut self) {
        self.entry = None;
    }
}

/// The helper's one cache (one helper process serves one cabinet).
pub static CACHE: Mutex<RomCache> = Mutex::new(RomCache { entry: None });

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_probed_rom_is_served_once_then_asked_again() {
        let mut c = RomCache::default();
        assert!(c.keep("games/a.nes", 200, vec![1, 2, 3]));
        assert_eq!(c.status_of("games/a.nes"), Some(200));
        assert_eq!(c.status_of("games/a.nes"), Some(200), "a HEAD does not consume it");
        assert_eq!(c.take("games/b.nes"), None);
        assert_eq!(c.take("games/a.nes"), Some((200, vec![1, 2, 3])));
        assert_eq!(c.take("games/a.nes"), None, "the GET consumed it");
    }

    #[test]
    fn failures_empty_and_oversized_answers_are_not_kept() {
        let mut c = RomCache::default();
        assert!(c.keep("games/a", 200, vec![1]));
        assert!(!c.keep("games/b", 401, vec![1]), "a refusal is not a ROM");
        assert_eq!(c.status_of("games/a"), None, "and it drops the older entry");
        assert!(!c.keep("games/c", 200, vec![]));
        assert!(!c.keep("games/d", 200, vec![0; MAX_BYTES + 1]));
        assert_eq!(c.status_of("games/d"), None);
    }

    #[test]
    fn clear_forgets() {
        let mut c = RomCache::default();
        c.keep("games/a", 200, vec![1]);
        c.clear();
        assert_eq!(c.take("games/a"), None);
    }
}
