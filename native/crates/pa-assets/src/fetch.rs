//! Fetching art: one helper for every loading-phase request (HTTP-23, HTTP-44).
//!
//! Every request goes through `pa_net::Http` (the bearer is attached when the URL is on the
//! server's origin), has a timeout of its own (DEV-03: the TS had none, so one stalled response
//! kept the overlay up forever), passes through the on-disk cache where a policy says so, and
//! decodes PNG off the thread the world ticks on.

use std::sync::Arc;
use std::time::Duration;

use pa_media::RgbaImage;
use pa_media::png::{DecodeOpts, decode_png};
use pa_net::Http;

use crate::cache::ArtCache;
use crate::{AssetError, FETCH_TIMEOUT};

/// The most pixels a fetched picture may declare (8 Mpx, 32 MiB of RGBA). The largest art there is
/// is a 2000×367 placed image; the PNG decoder alone would accept 64 Mpx.
pub const MAX_ART_PIXELS: u64 = 8 * 1024 * 1024;

/// How a response may be reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CachePolicy {
    /// Never read or written.
    Bypass,
    /// Always asked again with `If-None-Match`; the body is reused only on a 304
    /// (`/assets/tiled/**`, `/art/effect/*`, `/art/vehicle/*`).
    Revalidate,
    /// Used without a request when present (`/art/<kind>/<id>?v=<hash>`).
    Immutable,
}

/// The policy of an art URL: immutable when its query carries a non-empty `v`, else revalidated
/// (the server answers `private, no-cache` then).
pub fn policy_for_art_url(path: &str) -> CachePolicy {
    let query = path.split_once('?').map_or("", |(_, q)| q);
    let has_v = query.split('&').any(|kv| {
        kv.split_once('=')
            .is_some_and(|(k, v)| k == "v" && !v.is_empty())
    });
    if has_v {
        CachePolicy::Immutable
    } else {
        CachePolicy::Revalidate
    }
}

/// Per-fetch settings.
#[derive(Clone)]
pub struct FetchConfig {
    /// Deadline of one request (DEV-03).
    pub timeout: Duration,
    /// The disk cache, if any.
    pub cache: Option<Arc<ArtCache>>,
}

impl Default for FetchConfig {
    fn default() -> Self {
        Self {
            timeout: FETCH_TIMEOUT,
            cache: None,
        }
    }
}

impl std::fmt::Debug for FetchConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FetchConfig")
            .field("timeout", &self.timeout)
            .field("cache", &self.cache.is_some())
            .finish()
    }
}

/// A response body and where it came from.
pub struct Fetched {
    /// The body.
    pub bytes: Vec<u8>,
    /// It came from the disk cache (a hit, or a 304).
    pub from_cache: bool,
}

/// GET `path` through `http`, with the policy and the timeout. Any non-2xx is
/// [`AssetError::Status`].
pub async fn fetch_bytes(
    http: &Http,
    path: &str,
    policy: CachePolicy,
    cfg: &FetchConfig,
) -> Result<Fetched, AssetError> {
    let cache = match policy {
        CachePolicy::Bypass => None,
        _ => cfg.cache.as_deref(),
    };
    let cached = cache.and_then(|c| c.get(path));
    if policy == CachePolicy::Immutable
        && let Some(hit) = cached
    {
        return Ok(Fetched {
            bytes: hit.bytes,
            from_cache: true,
        });
    }
    let validator = cached.as_ref().and_then(|c| c.etag.as_deref());
    let resp = match tokio::time::timeout(cfg.timeout, http.get(path, validator)).await {
        Ok(r) => r?,
        Err(_) => return Err(AssetError::Timeout(path.to_owned())),
    };
    if resp.status == 304
        && let Some(hit) = cached
    {
        return Ok(Fetched {
            bytes: hit.bytes,
            from_cache: true,
        });
    }
    if !resp.is_ok() {
        return Err(AssetError::Status {
            path: path.to_owned(),
            status: resp.status,
        });
    }
    if let Some(c) = cache {
        c.put(
            path,
            resp.etag.as_deref(),
            resp.last_modified.as_deref(),
            &resp.body,
        );
    }
    Ok(Fetched {
        bytes: resp.body,
        from_cache: false,
    })
}

/// GET a JSON document.
pub async fn fetch_json(
    http: &Http,
    path: &str,
    policy: CachePolicy,
    cfg: &FetchConfig,
) -> Result<serde_json::Value, AssetError> {
    let f = fetch_bytes(http, path, policy, cfg).await?;
    serde_json::from_slice(&f.bytes).map_err(|e| AssetError::Json {
        path: path.to_owned(),
        reason: e.to_string(),
    })
}

/// The pixel count a PNG declares in its IHDR, without decoding (a 73-byte bomb must not reach a
/// decoder).
pub fn declared_png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    const SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    if bytes.len() < 24 || bytes[..8] != SIG || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    Some((w, h))
}

/// Decodes PNG bytes to straight RGBA8 off the calling task, refusing a picture that declares more
/// than [`MAX_ART_PIXELS`].
pub async fn decode_art(bytes: Vec<u8>) -> Result<RgbaImage, AssetError> {
    if let Some((w, h)) = declared_png_size(&bytes)
        && u64::from(w) * u64::from(h) > MAX_ART_PIXELS
    {
        return Err(AssetError::TooBig { w, h });
    }
    match tokio::task::spawn_blocking(move || decode_png(&bytes, DecodeOpts::default())).await {
        Ok(r) => r.map_err(AssetError::from),
        Err(e) => Err(AssetError::Decode(format!("the decoder stopped: {e}"))),
    }
}

/// GET and decode a PNG. A cached body that does not decode is dropped and fetched again once.
pub async fn fetch_image(
    http: &Http,
    path: &str,
    policy: CachePolicy,
    cfg: &FetchConfig,
) -> Result<RgbaImage, AssetError> {
    fetch_image_png(http, path, policy, cfg)
        .await
        .map(|(i, _)| i)
}

/// [`fetch_image`] that also hands back the PNG bytes it decoded, for a store that gives the pixels
/// back later and decodes them again on demand (`ArtStore::release_decoded`). Retaining the
/// compressed bytes (about 1.5 MB for the whole uponu zone against 18 MB decoded) is simpler than
/// reading them back from the disk cache, which is optional (`FetchConfig::cache`), revalidates and
/// can be pruned underneath a running client.
pub async fn fetch_image_png(
    http: &Http,
    path: &str,
    policy: CachePolicy,
    cfg: &FetchConfig,
) -> Result<(RgbaImage, Arc<[u8]>), AssetError> {
    let f = fetch_bytes(http, path, policy, cfg).await?;
    match decode_art_shared(Arc::from(f.bytes)).await {
        Ok(r) => Ok(r),
        Err(e) if f.from_cache => {
            tracing::debug!(target: "pa_assets", "cached {path} does not decode ({e}); fetching it again");
            if let Some(c) = &cfg.cache {
                c.remove(path);
            }
            let f = fetch_bytes(http, path, CachePolicy::Bypass, cfg).await?;
            decode_art_shared(Arc::from(f.bytes)).await
        }
        Err(e) => Err(e),
    }
}

/// [`decode_art`] over shared bytes, giving the bytes back with the picture.
async fn decode_art_shared(bytes: Arc<[u8]>) -> Result<(RgbaImage, Arc<[u8]>), AssetError> {
    if let Some((w, h)) = declared_png_size(&bytes)
        && u64::from(w) * u64::from(h) > MAX_ART_PIXELS
    {
        return Err(AssetError::TooBig { w, h });
    }
    let b = bytes.clone();
    match tokio::task::spawn_blocking(move || decode_png(&b, DecodeOpts::default())).await {
        Ok(r) => r.map(|i| (i, bytes)).map_err(AssetError::from),
        Err(e) => Err(AssetError::Decode(format!("the decoder stopped: {e}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_policy_follows_the_query() {
        assert_eq!(
            policy_for_art_url("/art/character/char_0?v=5e4d8da8d77b"),
            CachePolicy::Immutable
        );
        assert_eq!(
            policy_for_art_url("/art/character/char_0?x=1&v=abc"),
            CachePolicy::Immutable
        );
        assert_eq!(
            policy_for_art_url("/art/character/char_0"),
            CachePolicy::Revalidate
        );
        assert_eq!(
            policy_for_art_url("/art/character/char_0?v="),
            CachePolicy::Revalidate
        );
        assert_eq!(
            policy_for_art_url("/art/effect/scuffle"),
            CachePolicy::Revalidate
        );
    }

    #[test]
    fn a_declared_size_is_read_from_the_header() {
        let png = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/art/served/art/character/char_0.png"),
        )
        .unwrap();
        assert_eq!(declared_png_size(&png), Some((112, 128)));
        assert_eq!(declared_png_size(b"not a png at all, no"), None);
    }

    #[tokio::test]
    async fn a_bomb_is_refused_before_a_decoder_sees_it() {
        let mut bomb = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13];
        bomb.extend_from_slice(b"IHDR");
        bomb.extend_from_slice(&30000u32.to_be_bytes());
        bomb.extend_from_slice(&30000u32.to_be_bytes());
        bomb.extend_from_slice(&[8, 6, 0, 0, 0]);
        match decode_art(bomb).await {
            Err(AssetError::TooBig { w: 30000, h: 30000 }) => {}
            other => panic!("{other:?}"),
        }
    }
}
