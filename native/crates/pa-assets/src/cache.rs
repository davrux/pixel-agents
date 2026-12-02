//! The on-disk art cache (render.md §5, HTTP-44): the browser's HTTP cache the web client had for
//! free.
//!
//! * `/art/<kind>/<id>?v=<hash>` is immutable for that URL: a hit is used without a request.
//! * everything else (`/art/effect/*`, `/art/vehicle/*`, `/assets/tiled/**`) is REVALIDATED on
//!   every use with `If-None-Match`, because the server sends `max-age=0` and a re-baked sheet must
//!   show at once. "Never revalidate" once silently misaligned every tile.
//!
//! The cache key includes the server origin and the account, because a private zone's art is behind
//! the session gate: one account's cache is never answered to another. It is bounded
//! ([`MAX_ENTRIES`], [`MAX_BYTES`]; the oldest write goes first) so that a long-lived install does
//! not collect every `?v=` the world ever had. Nothing about it may keep the world from loading: any
//! I/O error is a miss.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use sha2::{Digest, Sha256};

/// Most entries kept.
pub const MAX_ENTRIES: usize = 1024;
/// Most bytes kept.
pub const MAX_BYTES: u64 = 96 * 1024 * 1024;
/// The largest body worth caching.
pub const MAX_ENTRY_BYTES: usize = 16 * 1024 * 1024;

/// A cached response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedEntry {
    /// The body.
    pub bytes: Vec<u8>,
    /// The `ETag` it came with, verbatim (quotes included): sent back as `If-None-Match`.
    pub etag: Option<String>,
    /// `Last-Modified`.
    pub last_modified: Option<String>,
}

/// The cache of one (origin, account).
#[derive(Debug, Clone)]
pub struct ArtCache {
    dir: PathBuf,
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

fn digest(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update([0u8]);
    }
    hex(&h.finalize())
}

impl ArtCache {
    /// Opens (creating it) the cache of `origin` and `account` under `base`, and prunes it.
    /// `None` when the directory cannot be made: the caller then runs without a cache.
    pub fn open(base: &Path, origin: &str, account: &str) -> Option<ArtCache> {
        let dir = base.join(&digest(&[origin, account])[..16]);
        if let Err(e) = fs::create_dir_all(&dir) {
            tracing::warn!(target: "pa_assets", "no art cache at {}: {e}", dir.display());
            return None;
        }
        let c = ArtCache { dir };
        c.prune();
        Some(c)
    }

    /// The directory of this cache.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn stem(&self, path: &str) -> PathBuf {
        self.dir.join(&digest(&[path])[..32])
    }

    /// The cached response for `path` (the request path with its query), if a whole one exists.
    pub fn get(&self, path: &str) -> Option<CachedEntry> {
        let stem = self.stem(path);
        let meta: serde_json::Value =
            serde_json::from_slice(&fs::read(stem.with_extension("meta")).ok()?).ok()?;
        if meta.get("path").and_then(|p| p.as_str()) != Some(path) {
            return None; // a digest collision, or somebody else's file: not ours
        }
        let bytes = fs::read(stem.with_extension("bin")).ok()?;
        if meta.get("len").and_then(serde_json::Value::as_u64) != Some(bytes.len() as u64) {
            return None; // a torn write
        }
        let text = |k: &str| meta.get(k).and_then(|v| v.as_str()).map(str::to_owned);
        Some(CachedEntry {
            bytes,
            etag: text("etag"),
            last_modified: text("lm"),
        })
    }

    /// Stores a response. The body goes first and the meta second, each through a rename, so a
    /// reader sees either a whole entry or none.
    pub fn put(&self, path: &str, etag: Option<&str>, last_modified: Option<&str>, bytes: &[u8]) {
        if bytes.len() > MAX_ENTRY_BYTES || (etag.is_none() && last_modified.is_none()) {
            return; // nothing to revalidate with, and nothing immutable worth keeping
        }
        let stem = self.stem(path);
        let meta = serde_json::json!({
            "path": path, "etag": etag, "lm": last_modified, "len": bytes.len(),
        });
        let write = |ext: &str, data: &[u8]| -> std::io::Result<()> {
            let fin = stem.with_extension(ext);
            let tmp = stem.with_extension(format!("{ext}.tmp{}", std::process::id()));
            fs::write(&tmp, data)?;
            fs::rename(&tmp, &fin)
        };
        if let Err(e) =
            write("bin", bytes).and_then(|()| write("meta", meta.to_string().as_bytes()))
        {
            tracing::debug!(target: "pa_assets", "art cache write failed: {e}");
        }
    }

    /// Forgets `path` (a cached body that does not decode).
    pub fn remove(&self, path: &str) {
        let stem = self.stem(path);
        let _ = fs::remove_file(stem.with_extension("meta"));
        let _ = fs::remove_file(stem.with_extension("bin"));
    }

    /// Drops the oldest entries beyond the bounds, and stray temporary files.
    fn prune(&self) {
        let Ok(rd) = fs::read_dir(&self.dir) else {
            return;
        };
        let mut entries: Vec<(SystemTime, PathBuf, u64)> = Vec::new();
        for e in rd.flatten() {
            let p = e.path();
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            if name.contains(".tmp") {
                let _ = fs::remove_file(&p);
                continue;
            }
            if p.extension().and_then(|x| x.to_str()) == Some("meta") {
                let size = fs::metadata(p.with_extension("bin")).map_or(0, |m| m.len());
                let at = e
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                entries.push((at, p, size));
            }
        }
        let mut total: u64 = entries.iter().map(|e| e.2).sum();
        if entries.len() <= MAX_ENTRIES && total <= MAX_BYTES {
            return;
        }
        entries.sort_by_key(|e| e.0);
        let (mut count, keep_bytes, keep_count) =
            (entries.len(), MAX_BYTES / 4 * 3, MAX_ENTRIES / 4 * 3);
        for (_, meta, size) in entries {
            if count <= keep_count && total <= keep_bytes {
                break;
            }
            let _ = fs::remove_file(&meta);
            let _ = fs::remove_file(meta.with_extension("bin"));
            count -= 1;
            total = total.saturating_sub(size);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pa-assets-cache-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn round_trip_and_the_scope_separates_accounts() {
        let base = tmp("rt");
        let a = ArtCache::open(&base, "http://h:1", "alice").unwrap();
        let b = ArtCache::open(&base, "http://h:1", "bob").unwrap();
        let c = ArtCache::open(&base, "http://other:1", "alice").unwrap();
        assert_ne!(a.dir(), b.dir());
        assert_ne!(a.dir(), c.dir());
        a.put("/art/x?v=1", Some("\"abc\""), None, b"png");
        let hit = a.get("/art/x?v=1").unwrap();
        assert_eq!(hit.bytes, b"png");
        assert_eq!(hit.etag.as_deref(), Some("\"abc\""));
        assert!(
            b.get("/art/x?v=1").is_none(),
            "another account never sees it"
        );
        assert!(
            c.get("/art/x?v=1").is_none(),
            "another server never sees it"
        );
        a.remove("/art/x?v=1");
        assert!(a.get("/art/x?v=1").is_none());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn nothing_to_validate_with_is_not_stored() {
        let base = tmp("nov");
        let a = ArtCache::open(&base, "o", "a").unwrap();
        a.put("/p", None, None, b"x");
        assert!(a.get("/p").is_none());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_torn_entry_is_a_miss() {
        let base = tmp("torn");
        let a = ArtCache::open(&base, "o", "a").unwrap();
        a.put("/p", Some("\"e\""), None, b"0123456789");
        let bin = a.stem("/p").with_extension("bin");
        fs::write(&bin, b"0123").unwrap();
        assert!(a.get("/p").is_none());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn the_cache_is_bounded() {
        let base = tmp("prune");
        let a = ArtCache::open(&base, "o", "a").unwrap();
        for i in 0..MAX_ENTRIES + 40 {
            a.put(&format!("/p/{i}"), Some("\"e\""), None, b"x");
        }
        let b = ArtCache::open(&base, "o", "a").unwrap();
        let left = fs::read_dir(b.dir())
            .unwrap()
            .flatten()
            .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("meta"))
            .count();
        assert!(left <= MAX_ENTRIES / 4 * 3, "{left} entries left");
        let _ = fs::remove_dir_all(&base);
    }
}
