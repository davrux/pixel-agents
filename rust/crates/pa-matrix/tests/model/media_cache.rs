//! The media cache (MATRIX-74): authenticated media first with the token in a header, the legacy
//! route on 400, 401 and 404, the caps, one download per address, the byte bound with least recently
//! used eviction, seeded uploads, encrypted downloads, and everything freed on sign-out.
#![allow(missing_docs)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pa_matrix::model::attach::{self, EncryptedFile, FileContent, ImageContent};
use pa_matrix::model::media_cache::{Fetched, MediaCache, MediaFetcher};

type Answer = (String, u16, Vec<u8>, Option<u64>);

#[derive(Default)]
struct Fake {
    calls: Mutex<Vec<(String, Option<String>)>>,
    /// url fragment -> (status, body, declared length)
    answers: Mutex<Vec<Answer>>,
    delay_ms: AtomicUsize,
}

impl Fake {
    fn answer(&self, frag: &str, status: u16, body: Vec<u8>) {
        self.answers.lock().unwrap().push((frag.to_owned(), status, body, None));
    }
    fn calls(&self) -> Vec<(String, Option<String>)> {
        self.calls.lock().unwrap().clone()
    }
}

impl MediaFetcher for Fake {
    fn get<'a>(
        &'a self,
        url: &'a str,
        bearer: Option<&'a str>,
        _cap: usize,
    ) -> futures_util::future::BoxFuture<'a, Result<Fetched, ()>> {
        Box::pin(async move {
            self.calls
                .lock()
                .unwrap()
                .push((url.to_owned(), bearer.map(str::to_owned)));
            let d = self.delay_ms.load(Ordering::SeqCst);
            if d > 0 {
                tokio::time::sleep(Duration::from_millis(d as u64)).await;
            }
            let a = self
                .answers
                .lock()
                .unwrap()
                .iter()
                .find(|(f, ..)| url.contains(f.as_str()))
                .cloned();
            match a {
                Some((_, status, body, declared)) => Ok(Fetched {
                    status,
                    declared: declared.or(Some(body.len() as u64)),
                    body,
                }),
                None => Ok(Fetched {
                    status: 404,
                    body: Vec::new(),
                    declared: None,
                }),
            }
        })
    }
}

fn cache(cap: usize, fake: &Arc<Fake>) -> MediaCache {
    MediaCache::new(cap, "https://hs.test", Some("tok".into()), fake.clone())
}

fn file(url: &str) -> FileContent {
    FileContent {
        msgtype: "m.file".into(),
        body: "f".into(),
        mimetype: "".into(),
        size: 0.0,
        url: Some(url.into()),
        file: None,
    }
}

#[tokio::test]
async fn authenticated_first_then_legacy_and_the_token_never_in_the_url() {
    let fake = Arc::new(Fake::default());
    fake.answer("/_matrix/client/v1/media/download/hs.test/a", 200, b"authed".to_vec());
    fake.answer("/_matrix/client/v1/media/download/hs.test/b", 404, vec![]);
    fake.answer("/_matrix/media/v3/download/hs.test/b", 200, b"legacy".to_vec());
    let c = cache(1 << 20, &fake);
    assert_eq!(&**c.file(&file("mxc://hs.test/a")).await.unwrap(), b"authed");
    assert_eq!(&**c.file(&file("mxc://hs.test/b")).await.unwrap(), b"legacy");
    let calls = fake.calls();
    assert_eq!(
        calls[0],
        (
            "https://hs.test/_matrix/client/v1/media/download/hs.test/a?allow_redirect=true".into(),
            Some("tok".into())
        )
    );
    // The fallback carries no authorisation; no URL ever contains the token.
    assert_eq!(
        calls[2],
        (
            "https://hs.test/_matrix/media/v3/download/hs.test/b?allow_redirect=true".into(),
            None
        )
    );
    assert!(calls.iter().all(|(u, _)| !u.contains("tok")));
}

#[tokio::test]
async fn a_403_or_a_500_does_not_fall_back_and_is_worded() {
    let fake = Arc::new(Fake::default());
    fake.answer("download/hs.test/f", 403, vec![]);
    fake.answer("download/hs.test/s", 500, vec![]);
    fake.answer("download/hs.test/g", 401, vec![]);
    let c = cache(1 << 20, &fake);
    assert_eq!(
        c.file(&file("mxc://hs.test/f")).await.unwrap_err().0,
        "You don't have access to this file."
    );
    assert_eq!(
        c.file(&file("mxc://hs.test/s")).await.unwrap_err().0,
        "Couldn't load this file."
    );
    assert_eq!(fake.calls().len(), 2, "no legacy request after 403 or 500");
    // 401 falls back to the legacy route (which answers 401 as well here, a plain failure).
    assert_eq!(
        c.file(&file("mxc://hs.test/g")).await.unwrap_err().0,
        "Couldn't load this file."
    );
    assert_eq!(fake.calls().len(), 4);
    assert_eq!(fake.calls()[3].1, None);
    let mut none = file("x");
    none.url = None;
    assert_eq!(c.file(&none).await.unwrap_err().0, "This file has no address.");
    let mut bad = file("mxc://hs.test/ok");
    bad.url = Some("mxc://hs.test/a b".into());
    assert_eq!(
        c.file(&bad).await.unwrap_err().0,
        "This file has an address this client cannot read."
    );
}

#[tokio::test]
async fn pictures_have_a_16_mib_cap_by_declared_length() {
    let fake = Arc::new(Fake::default());
    fake.answers
        .lock()
        .unwrap()
        .push(("download/hs.test/big".into(), 200, vec![], Some(17 * 1024 * 1024)));
    let c = cache(1 << 20, &fake);
    let img = ImageContent {
        body: "x".into(),
        mimetype: "image/png".into(),
        size: 0.0,
        w: None,
        h: None,
        url: Some("mxc://hs.test/big".into()),
        file: None,
    };
    assert_eq!(
        c.image(&img).await.unwrap_err().0,
        "That picture is larger than this client will download (limit 16 MB)."
    );
}

#[tokio::test]
async fn the_cache_stays_under_its_byte_cap_and_evicts_the_least_recently_used() {
    let fake = Arc::new(Fake::default());
    for i in 0..6 {
        fake.answer(&format!("download/hs.test/m{i}"), 200, vec![i as u8; 400]);
    }
    let c = cache(1000, &fake);
    for i in 0..6 {
        c.file(&file(&format!("mxc://hs.test/m{i}"))).await.unwrap();
        assert!(c.held_bytes() <= 1000, "held {} after {i}", c.held_bytes());
        // Touch the first one every time so it is never the oldest.
        c.file(&file("mxc://hs.test/m0")).await.unwrap();
    }
    assert_eq!(c.len(), 2);
    let before = fake.calls().len();
    // m0 stayed (touched); m1 was evicted and downloads again.
    c.file(&file("mxc://hs.test/m0")).await.unwrap();
    assert_eq!(fake.calls().len(), before);
    c.file(&file("mxc://hs.test/m1")).await.unwrap();
    assert_eq!(fake.calls().len(), before + 1);
    // An entry larger than the whole cap is handed out and not kept.
    fake.answer("download/hs.test/huge", 200, vec![9; 5000]);
    assert_eq!(c.file(&file("mxc://hs.test/huge")).await.unwrap().len(), 5000);
    assert!(c.held_bytes() <= 1000);
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_callers_share_one_download() {
    let fake = Arc::new(Fake::default());
    fake.delay_ms.store(100, Ordering::SeqCst);
    fake.answer("download/hs.test/shared", 200, b"bytes".to_vec());
    let c = cache(1 << 20, &fake);
    let f = file("mxc://hs.test/shared");
    let (a, b, d) = tokio::join!(c.file(&f), c.file(&f), c.file(&f));
    assert_eq!(&**a.unwrap(), b"bytes");
    assert_eq!(&**b.unwrap(), b"bytes");
    assert_eq!(&**d.unwrap(), b"bytes");
    assert_eq!(fake.calls().len(), 1);
}

#[tokio::test]
async fn our_own_upload_is_seeded_and_never_downloaded_back() {
    let fake = Arc::new(Fake::default());
    let c = cache(1 << 20, &fake);
    c.seed("mxc://hs.test/mine", b"my bytes".to_vec());
    assert_eq!(&**c.file(&file("mxc://hs.test/mine")).await.unwrap(), b"my bytes");
    assert!(fake.calls().is_empty());
}

#[tokio::test]
async fn encrypted_downloads_are_verified_then_decrypted() {
    let fake = Arc::new(Fake::default());
    let enc = attach::encrypt_attachment(b"secret picture bytes").unwrap();
    fake.answer("download/hs.test/enc", 200, enc.ciphertext.clone());
    let mut f = enc.file.clone();
    f.url = "mxc://hs.test/enc".into();
    let content = FileContent {
        msgtype: "m.file".into(),
        body: "s".into(),
        mimetype: "".into(),
        size: 0.0,
        url: None,
        file: Some(f.clone()),
    };
    let c = cache(1 << 20, &fake);
    assert_eq!(&**c.file(&content).await.unwrap(), b"secret picture bytes");
    // A tampered hash is refused, with the integrity words.
    let bad = EncryptedFile {
        sha256: "AAAA".into(),
        ..f
    };
    let tampered = FileContent {
        file: Some(bad),
        ..content
    };
    let c2 = cache(1 << 20, &fake);
    assert_eq!(
        c2.file(&tampered).await.unwrap_err().0,
        "This picture failed its integrity check and was not opened."
    );
}

#[tokio::test]
async fn avatars_must_sniff_as_pictures() {
    let fake = Arc::new(Fake::default());
    fake.answer("thumbnail/hs.test/av", 200, b"<svg onload=alert(1)>".to_vec());
    fake.answer(
        "thumbnail/hs.test/ok",
        200,
        [&[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a][..], &[0; 20]].concat(),
    );
    let c = cache(1 << 20, &fake);
    assert_eq!(
        c.avatar("mxc://hs.test/av", Some(64)).await.unwrap_err().0,
        "Not a displayable picture."
    );
    assert!(c.avatar("mxc://hs.test/ok", Some(64)).await.is_ok());
    assert!(
        fake.calls()
            .iter()
            .any(|(u, _)| u.contains("thumbnail/hs.test/ok?width=64&height=64&method=crop"))
    );
    assert_eq!(
        c.avatar("http://nope", Some(64)).await.unwrap_err().0,
        "Not a media address."
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn sign_out_frees_everything_and_refuses_what_is_in_flight() {
    let fake = Arc::new(Fake::default());
    fake.delay_ms.store(150, Ordering::SeqCst);
    fake.answer("download/hs.test/slow", 200, vec![1; 100]);
    fake.answer("download/hs.test/kept", 200, vec![2; 100]);
    let c = cache(1 << 20, &fake);
    c.file(&file("mxc://hs.test/kept")).await.unwrap();
    assert!(c.held_bytes() > 0);
    let c2 = c.clone();
    let inflight = tokio::spawn(async move { c2.file(&file("mxc://hs.test/slow")).await });
    tokio::time::sleep(Duration::from_millis(30)).await;
    c.clear();
    assert_eq!(c.held_bytes(), 0);
    assert!(c.is_empty());
    assert_eq!(inflight.await.unwrap().unwrap_err().0, "Signed out.");
    assert_eq!(c.held_bytes(), 0, "nothing stored after sign-out");
    assert_eq!(c.file(&file("mxc://hs.test/kept")).await.unwrap_err().0, "Signed out.");
    c.seed("mxc://hs.test/late", vec![0; 10]);
    assert_eq!(c.held_bytes(), 0);
}

/// MATRIX-74: SHA-256 and AES over a big attachment run on a blocking thread, so the runtime's
/// workers keep serving other tasks meanwhile. On a one-thread runtime a decrypt that ran inline
/// would let no timer fire until it was done.
#[tokio::test(flavor = "current_thread")]
async fn decrypting_a_big_file_does_not_stall_the_runtime() {
    let fake = Arc::new(Fake::default());
    let enc = attach::encrypt_attachment(&vec![7u8; 24 << 20]).unwrap();
    fake.answer("download/hs.test/big", 200, enc.ciphertext.clone());
    let mut f = enc.file.clone();
    f.url = "mxc://hs.test/big".into();
    let content = FileContent {
        msgtype: "m.file".into(),
        body: "big".into(),
        mimetype: "".into(),
        size: 0.0,
        url: None,
        file: Some(f),
    };
    let c = cache(64 << 20, &fake);
    let ticks = Arc::new(AtomicUsize::new(0));
    let t2 = ticks.clone();
    let ticker = tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(5)).await;
            t2.fetch_add(1, Ordering::SeqCst);
        }
    });
    let started = std::time::Instant::now();
    let bytes = c.file(&content).await.unwrap();
    let took = started.elapsed();
    ticker.abort();
    assert_eq!(bytes.len(), 24 << 20);
    // A timer fires every 5 ms; an inline decrypt of this size takes far longer than that.
    let expected = (took.as_millis() / 5) as usize;
    assert!(
        ticks.load(Ordering::SeqCst) * 2 >= expected.min(20),
        "{} ticks in {took:?}: the runtime was blocked",
        ticks.load(Ordering::SeqCst)
    );
}

/// The service hands the cache the cache's own default: one number, 24 MiB, and a config built
/// without a size of its own carries exactly that number to the cache.
#[test]
fn the_service_applies_the_cache_default() {
    assert_eq!(pa_matrix::model::media_cache::DEFAULT_CAP_BYTES, 24 * 1024 * 1024);
    let config = pa_matrix::service::MatrixConfig::new(
        "",
        pa_matrix::session::StorePaths {
            dir: std::env::temp_dir().join("pa-matrix-unused"),
        },
    );
    assert_eq!(config.media_cache_bytes, pa_matrix::model::media_cache::DEFAULT_CAP_BYTES);
}
