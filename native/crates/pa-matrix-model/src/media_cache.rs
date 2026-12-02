//! Media download with a bounded byte LRU (MATRIX-74, matrix.md §3.2 and media.ts): authenticated
//! media first, the legacy route only when the server does not know the new one, the token in a
//! header only, size caps, the blob type never taken from the server, one download per key shared
//! by concurrent callers, our own upload pre-seeded so it never downloads back, everything freed
//! on sign-out. Unlike the TypeScript, which keeps every blob until sign-out, the cache is bounded
//! (DEV-MXM-03): the least recently used entries leave first, and what leaves is simply downloaded
//! again.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use futures_util::StreamExt as _;
use pa_matrix_session::MatrixClient;
use pa_media::RgbaImage;
use tokio::sync::OnceCell;

use crate::attach::{
    self, EncryptedFile, FileContent, ImageContent, MAX_DOWNLOAD_BYTES, MAX_IMAGE_BYTES,
    MediaRoute, Thumb,
};
use crate::vm::ModelError;

/// The default byte cap of the cache: 24 MiB of bytes and decoded pictures together. It was 64 MiB;
/// the anonymous memory budget of the whole client is 100 MB, and a picture that falls out of the
/// LRU is simply downloaded again (thumbnails are capped at 256 px by the host).
pub const DEFAULT_CAP_BYTES: usize = 24 * 1024 * 1024;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// One answer of the homeserver's media endpoint.
#[derive(Debug)]
pub struct Fetched {
    /// HTTP status.
    pub status: u16,
    /// The body (already capped).
    pub body: Vec<u8>,
    /// `Content-Length`, when sent.
    pub declared: Option<u64>,
}

/// What the cache needs from the network: a GET with an optional bearer token and a body cap.
pub trait MediaFetcher: Send + Sync {
    /// GETs `url` (`credentials: omit`, no referrer); a body over `cap` is cut and reported as
    /// longer than the cap by `body.len() > cap`.
    fn get<'a>(
        &'a self,
        url: &'a str,
        bearer: Option<&'a str>,
        cap: usize,
    ) -> futures_util::future::BoxFuture<'a, Result<Fetched, ()>>;
}

/// The production fetcher over a `reqwest` client (the app's one TLS configuration).
pub struct ReqwestFetcher(pub reqwest::Client);

impl MediaFetcher for ReqwestFetcher {
    fn get<'a>(
        &'a self,
        url: &'a str,
        bearer: Option<&'a str>,
        cap: usize,
    ) -> futures_util::future::BoxFuture<'a, Result<Fetched, ()>> {
        Box::pin(async move {
            let mut req = self.0.get(url);
            if let Some(t) = bearer {
                req = req.bearer_auth(t);
            }
            let resp = req.send().await.map_err(|_| ())?;
            let status = resp.status().as_u16();
            let declared = resp.content_length();
            let mut body = Vec::new();
            if (200..300).contains(&status) && declared.is_none_or(|d| d as usize <= cap) {
                let mut stream = resp.bytes_stream();
                while let Some(chunk) = stream.next().await {
                    let chunk = chunk.map_err(|_| ())?;
                    body.extend_from_slice(&chunk);
                    if body.len() > cap {
                        break;
                    }
                }
            }
            Ok(Fetched {
                status,
                body,
                declared,
            })
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Slot {
    /// Plain bytes of a download (decrypted).
    Bytes,
    /// A decoded picture.
    Decoded,
    /// A cropped avatar thumbnail; the key carries the size.
    Thumb,
}

type Key = (Slot, String);

#[derive(Clone)]
enum Entry {
    Bytes(Arc<Vec<u8>>),
    Image(Arc<RgbaImage>),
}

impl Entry {
    fn size(&self) -> usize {
        match self {
            Entry::Bytes(b) => b.len(),
            Entry::Image(i) => i.pixels.len(),
        }
    }
}

#[derive(Default)]
struct Lru {
    map: HashMap<Key, Entry>,
    order: VecDeque<Key>,
    bytes: usize,
}

impl Lru {
    fn touch(&mut self, k: &Key) {
        if let Some(p) = self.order.iter().position(|x| x == k) {
            self.order.remove(p);
        }
        self.order.push_back(k.clone());
    }
    fn get(&mut self, k: &Key) -> Option<Entry> {
        let e = self.map.get(k).cloned()?;
        self.touch(k);
        Some(e)
    }
    fn put(&mut self, k: Key, e: Entry, cap: usize) {
        if e.size() > cap {
            return;
        }
        if let Some(old) = self.map.remove(&k) {
            self.bytes -= old.size();
            if let Some(p) = self.order.iter().position(|x| *x == k) {
                self.order.remove(p);
            }
        }
        self.bytes += e.size();
        self.map.insert(k.clone(), e);
        self.order.push_back(k);
        while self.bytes > cap {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(old) = self.map.remove(&oldest) {
                self.bytes -= old.size();
            }
        }
    }
}

/// The cache. Cheap to clone.
#[derive(Clone)]
pub struct MediaCache {
    inner: Arc<Inner>,
}

type Cell = Arc<OnceCell<Result<Entry, ModelError>>>;

struct Inner {
    cap: usize,
    base_origin: String,
    token: Mutex<Option<String>>,
    fetcher: Arc<dyn MediaFetcher>,
    lru: Mutex<Lru>,
    inflight: Mutex<HashMap<Key, Cell>>,
    destroyed: AtomicBool,
}

impl MediaCache {
    /// A cache against `base_origin` (the homeserver's origin) with `token` for authenticated media.
    pub fn new(
        cap_bytes: usize,
        base_origin: &str,
        token: Option<String>,
        fetcher: Arc<dyn MediaFetcher>,
    ) -> MediaCache {
        MediaCache {
            inner: Arc::new(Inner {
                cap: cap_bytes,
                base_origin: base_origin.trim_end_matches('/').to_owned(),
                token: Mutex::new(token),
                fetcher,
                lru: Mutex::new(Lru::default()),
                inflight: Mutex::new(HashMap::new()),
                destroyed: AtomicBool::new(false),
            }),
        }
    }

    /// A cache for a session's client, fetching through `http`.
    pub fn for_client(
        client: &MatrixClient,
        http: reqwest::Client,
        cap_bytes: usize,
    ) -> MediaCache {
        let origin = origin_of(client.homeserver_base_url());
        MediaCache::new(
            cap_bytes,
            &origin,
            client.sdk().access_token(),
            Arc::new(ReqwestFetcher(http)),
        )
    }

    /// The byte cap.
    pub fn cap_bytes(&self) -> usize {
        self.inner.cap
    }

    /// Bytes held now (pictures count as their pixels).
    pub fn held_bytes(&self) -> usize {
        lock(&self.inner.lru).bytes
    }

    /// Number of entries held now.
    pub fn len(&self) -> usize {
        lock(&self.inner.lru).map.len()
    }

    /// Whether the cache holds nothing.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Frees everything and refuses everything still in flight (`Signed out.`); the cache is
    /// unusable afterwards.
    pub fn clear(&self) {
        self.inner.destroyed.store(true, Ordering::SeqCst);
        *lock(&self.inner.token) = None;
        *lock(&self.inner.lru) = Lru::default();
        lock(&self.inner.inflight).clear();
    }

    /// Registers bytes we already hold (the file just uploaded) under the address the server gave
    /// it, so our own echo never downloads back what we sent.
    pub fn seed(&self, mxc: &str, bytes: Vec<u8>) {
        if self.inner.destroyed.load(Ordering::SeqCst) || mxc.is_empty() {
            return;
        }
        lock(&self.inner.lru).put(
            (Slot::Bytes, mxc.to_owned()),
            Entry::Bytes(Arc::new(bytes)),
            self.inner.cap,
        );
    }

    fn cached(&self, k: &Key) -> Option<Entry> {
        lock(&self.inner.lru).get(k)
    }

    async fn once<F, Fut>(&self, key: Key, load: F) -> Result<Entry, ModelError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<Entry, ModelError>>,
    {
        if self.inner.destroyed.load(Ordering::SeqCst) {
            return Err(ModelError::local("Signed out."));
        }
        if let Some(e) = self.cached(&key) {
            return Ok(e);
        }
        let cell = lock(&self.inner.inflight)
            .entry(key.clone())
            .or_default()
            .clone();
        let r = cell.get_or_init(load).await.clone();
        lock(&self.inner.inflight).remove(&key);
        if self.inner.destroyed.load(Ordering::SeqCst) {
            return Err(ModelError::local("Signed out."));
        }
        if let Ok(e) = &r {
            lock(&self.inner.lru).put(key, e.clone(), self.inner.cap);
        }
        r
    }

    /// Downloads (and decrypts) the bytes behind an address, once per address.
    pub async fn bytes(
        &self,
        url: Option<&str>,
        file: Option<&EncryptedFile>,
        cap: usize,
        what: &'static str,
    ) -> Result<Arc<Vec<u8>>, ModelError> {
        let mxc = attach::media_key_of(url, file);
        if mxc.is_empty() {
            return Err(ModelError::local(format!("This {what} has no address.")));
        }
        let file = file.cloned();
        let this = self.clone();
        let m = mxc.clone();
        let e = self
            .once((Slot::Bytes, mxc), move || async move {
                let raw = this.fetch(&m, None, cap, what).await?;
                // SHA-256 and AES over up to 250 MiB: off the two I/O workers.
                let plain = match file {
                    Some(f) => tokio::task::spawn_blocking(move || {
                        attach::decrypt_attachment(&raw, &f).map_err(|e| ModelError(e.0))
                    })
                    .await
                    .map_err(|_| ModelError::local("Couldn't load this file."))??,
                    None => raw,
                };
                Ok(Entry::Bytes(Arc::new(plain)))
            })
            .await?;
        match e {
            Entry::Bytes(b) => Ok(b),
            Entry::Image(_) => Err(ModelError::local("Couldn't load this file.")),
        }
    }

    /// A picture row's pixels (MATRIX-75): downloaded (16 MiB cap), decrypted, decoded once.
    pub async fn image(&self, c: &ImageContent) -> Result<Arc<RgbaImage>, ModelError> {
        let key = attach::media_key_of(c.url.as_deref(), c.file.as_ref());
        if let Some(Entry::Image(i)) = self.cached(&(Slot::Decoded, key.clone())) {
            return Ok(i);
        }
        let bytes = self
            .bytes(
                c.url.as_deref(),
                c.file.as_ref(),
                MAX_IMAGE_BYTES,
                "picture",
            )
            .await?;
        // The type is the event's claim, allow-listed; undecodable bytes are the format message.
        // A 16 MiB picture takes long enough to decode to stall the I/O workers.
        let to_decode = bytes.clone();
        let img = tokio::task::spawn_blocking(move || decode_picture(&to_decode))
            .await
            .ok()
            .flatten()
            .ok_or_else(|| ModelError::local("this client can't display that picture format"))?;
        let img = Arc::new(img);
        if !self.inner.destroyed.load(Ordering::SeqCst) {
            lock(&self.inner.lru).put(
                (Slot::Decoded, key),
                Entry::Image(img.clone()),
                self.inner.cap,
            );
        }
        Ok(img)
    }

    /// A clicked file's bytes (250 MiB cap, nothing downloads until asked).
    pub async fn file(&self, c: &FileContent) -> Result<Arc<Vec<u8>>, ModelError> {
        self.bytes(
            c.url.as_deref(),
            c.file.as_ref(),
            MAX_DOWNLOAD_BYTES,
            "file",
        )
        .await
    }

    /// A clicked video's bytes; only the playable types (MATRIX-77).
    pub async fn video(&self, c: &FileContent) -> Result<Arc<Vec<u8>>, ModelError> {
        if attach::media_key_of(c.url.as_deref(), c.file.as_ref()).is_empty() {
            return Err(ModelError::local("This video has no address."));
        }
        if !attach::is_playable_video(c) {
            return Err(ModelError::local(
                "This client can't play that video format.",
            ));
        }
        self.bytes(
            c.url.as_deref(),
            c.file.as_ref(),
            MAX_DOWNLOAD_BYTES,
            "video",
        )
        .await
    }

    /// A cropped square avatar thumbnail, or the original with `px = None`; the bytes must sniff as
    /// a raster picture (MATRIX-44, MATRIX-78).
    pub async fn avatar(&self, mxc: &str, px: Option<u32>) -> Result<Arc<Vec<u8>>, ModelError> {
        if !mxc.starts_with("mxc://") {
            return Err(ModelError::local("Not a media address."));
        }
        let key = (
            Slot::Thumb,
            format!("{mxc}|{}", px.map_or("orig".into(), |p| p.to_string())),
        );
        let this = self.clone();
        let m = mxc.to_owned();
        let e = self
            .once(key, move || async move {
                let raw = this
                    .fetch(
                        &m,
                        px.map(|p| Thumb {
                            width: f64::from(p),
                            height: f64::from(p),
                        }),
                        MAX_IMAGE_BYTES,
                        "picture",
                    )
                    .await?;
                if attach::sniff_image_type(&raw).is_none() {
                    return Err(ModelError::local("Not a displayable picture."));
                }
                Ok(Entry::Bytes(Arc::new(raw)))
            })
            .await?;
        match e {
            Entry::Bytes(b) => Ok(b),
            Entry::Image(_) => Err(ModelError::local("Not a displayable picture.")),
        }
    }

    /// Authenticated media first, the legacy route only on 400, 401 or 404 (§3.2).
    async fn fetch(
        &self,
        mxc: &str,
        thumb: Option<Thumb>,
        cap: usize,
        what: &str,
    ) -> Result<Vec<u8>, ModelError> {
        let token = lock(&self.inner.token).clone();
        let origin = &self.inner.base_origin;
        if let (Some(url), Some(t)) = (
            attach::mxc_to_http(origin, mxc, thumb, MediaRoute::Authenticated),
            token.as_deref(),
        ) {
            let res = self
                .inner
                .fetcher
                .get(&url, Some(t), cap)
                .await
                .map_err(|()| unreachable_error(what))?;
            if (200..300).contains(&res.status) {
                return capped(res, cap, what);
            }
            if !matches!(res.status, 400 | 401 | 404) {
                return Err(status_error(res.status, what));
            }
        }
        let Some(url) = attach::mxc_to_http(origin, mxc, thumb, MediaRoute::Legacy) else {
            return Err(ModelError::local(format!(
                "This {what} has an address this client cannot read."
            )));
        };
        let res = self
            .inner
            .fetcher
            .get(&url, None, cap)
            .await
            .map_err(|()| unreachable_error(what))?;
        if !(200..300).contains(&res.status) {
            return Err(status_error(res.status, what));
        }
        capped(res, cap, what)
    }
}

fn unreachable_error(what: &str) -> ModelError {
    ModelError::local(format!(
        "Couldn't reach the homeserver to load this {what}."
    ))
}

fn capped(res: Fetched, cap: usize, what: &str) -> Result<Vec<u8>, ModelError> {
    if res.declared.is_some_and(|d| d as usize > cap) || res.body.len() > cap {
        return Err(ModelError::local(format!(
            "That {what} is larger than this client will download (limit {} MB).",
            cap / 1024 / 1024
        )));
    }
    Ok(res.body)
}

fn status_error(status: u16, what: &str) -> ModelError {
    match status {
        404 => ModelError::local(format!("This {what} is no longer on the server.")),
        403 => ModelError::local(format!("You don't have access to this {what}.")),
        _ => ModelError::local(format!("Couldn't load this {what}.")),
    }
}

/// The first frame of a picture, upright, as straight RGBA.
pub fn decode_picture(bytes: &[u8]) -> Option<RgbaImage> {
    pa_media::decode_picture(bytes).ok()
}

fn origin_of(base: &str) -> String {
    match base.find("://") {
        Some(i) => {
            let rest = &base[i + 3..];
            let end = rest.find('/').unwrap_or(rest.len());
            base[..i + 3 + end].to_owned()
        }
        None => base.to_owned(),
    }
}
