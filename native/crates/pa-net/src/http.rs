//! HTTP-13, HTTP-42: the one HTTP client factory (reqwest on the TOFU config), the bearer, and
//! the response type every route client reads.

use std::sync::{Arc, RwLock};
use std::time::Duration;

use crate::NetError;
use crate::error::from_reqwest;
use crate::origin::Origin;

/// Connect timeout of every request. Chromium sets none; the OS gives up after minutes. Slow
/// transfers are NOT cut off by this, only the establishment of a connection.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Idle-read timeout: a connection that sends nothing for this long fails; a slow but steady
/// download or a patient pairing poll does not.
pub const READ_TIMEOUT: Duration = Duration::from_secs(60);
/// The most a response body may hold before it is refused (the largest legitimate download is an
/// arcade bundle).
pub const MAX_BODY_BYTES: usize = 256 * 1024 * 1024;

/// Where the bearer comes from (the desktop token; refreshed after sign-in). Read on EVERY call,
/// never captured (http.md 3.7), so a sign-out takes effect on the next request.
pub trait TokenSource: Send + Sync {
    /// Current bearer, if signed in. An empty string counts as absent.
    fn token(&self) -> Option<String>;
}

/// A bearer that never changes (or is absent): for tests and tools.
#[derive(Debug, Clone, Default)]
pub struct FixedToken(pub Option<String>);

impl TokenSource for FixedToken {
    fn token(&self) -> Option<String> {
        self.0.clone()
    }
}

/// A bearer the sign-in flow sets and the sign-out flow clears.
#[derive(Debug, Clone, Default)]
pub struct SharedToken(Arc<RwLock<Option<String>>>);

impl SharedToken {
    /// A holder with no token.
    pub fn new() -> SharedToken {
        SharedToken::default()
    }
    /// Stores (or, with `None`, clears) the token.
    pub fn set(&self, token: Option<String>) {
        *self
            .0
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = token;
    }
}

impl TokenSource for SharedToken {
    fn token(&self) -> Option<String> {
        self.0
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

/// An HTTP response, fully read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    /// Status.
    pub status: u16,
    /// ETag.
    pub etag: Option<String>,
    /// Content type.
    pub content_type: Option<String>,
    /// `Last-Modified`.
    pub last_modified: Option<String>,
    /// `Cache-Control`.
    pub cache_control: Option<String>,
    /// All headers, names lower-cased, in the order received.
    pub headers: Vec<(String, String)>,
    /// Body.
    pub body: Vec<u8>,
}

impl HttpResponse {
    /// Status 200-299.
    pub fn is_ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// First header of that name (case-insensitive).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// The body as JSON, or `None` when it is not (`res.json().catch(() => null)`).
    pub fn json(&self) -> Option<serde_json::Value> {
        serde_json::from_slice(&self.body).ok()
    }

    /// `body.error` when the body is a JSON object whose `error` is a string.
    pub fn error_text(&self) -> Option<String> {
        match self.json()? {
            serde_json::Value::Object(m) => match m.get("error") {
                Some(serde_json::Value::String(s)) => Some(s.clone()),
                _ => None,
            },
            _ => None,
        }
    }

    /// Converts a non-2xx answer to the error carrying the server's reason verbatim
    /// (`body.error`, else `HTTP <status>`): the mapping of art saves and television uploads.
    pub fn refusal(&self) -> NetError {
        NetError::Status {
            status: self.status,
            reason: self
                .error_text()
                .unwrap_or_else(|| format!("HTTP {}", self.status)),
        }
    }
}

/// The HTTP client factory (reqwest on the TOFU config, bearer, system proxy, no cookies).
#[derive(Clone)]
pub struct Http {
    /// Server origin.
    pub origin: Origin,
    tls: Arc<rustls::ClientConfig>,
    tokens: Arc<dyn TokenSource>,
    client: Result<reqwest::Client, String>,
}

impl std::fmt::Debug for Http {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Http")
            .field("origin", &self.origin.as_str())
            .finish_non_exhaustive()
    }
}

/// The client every part of the app shares the TLS trust of: HTTP/1.1, the system proxy
/// (`HTTP(S)_PROXY`/`NO_PROXY` everywhere, and the OS settings where reqwest reads them), no
/// cookie store, redirects followed, a connect and an idle-read timeout. Also what matrix-sdk is
/// handed.
pub fn reqwest_client(tls: &Arc<rustls::ClientConfig>) -> reqwest::Result<reqwest::Client> {
    let mut config = (**tls).clone();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    reqwest::Client::builder()
        .use_preconfigured_tls(config)
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
        .tcp_nodelay(true)
        .user_agent(concat!("pixel-agents-native/", env!("CARGO_PKG_VERSION")))
        .build()
}

impl Http {
    /// Creates the client.
    pub fn new(
        origin: Origin,
        tls: Arc<rustls::ClientConfig>,
        tokens: Arc<dyn TokenSource>,
    ) -> Http {
        let client = reqwest_client(&tls).map_err(|e| crate::error::chain_text(&e));
        Http {
            origin,
            tls,
            tokens,
            client,
        }
    }

    /// The shared TLS config (for Mumble, LiveKit, yawc).
    pub fn tls(&self) -> Arc<rustls::ClientConfig> {
        self.tls.clone()
    }

    /// The bearer currently in use.
    pub fn bearer(&self) -> Option<String> {
        self.tokens.token().filter(|t| !t.is_empty())
    }

    /// The token source (the session task reads it at each join).
    pub fn token_source(&self) -> Arc<dyn TokenSource> {
        self.tokens.clone()
    }

    /// The underlying reqwest client (a cheap clone sharing the pool), for callers that stream.
    pub fn reqwest(&self) -> Result<reqwest::Client, NetError> {
        self.client.clone().map_err(NetError::Transport)
    }

    /// The URL of `path`: the join rule of `serverFetch`.
    pub fn url(&self, path: &str) -> String {
        self.origin.join(path)
    }

    /// Whether `url` is on the configured origin (scheme, host and port).
    pub fn is_same_origin(&self, url: &url::Url) -> bool {
        url.origin() == self.origin.0.origin()
    }

    /// A request for `path` with the bearer attached when there is one AND the URL is on the
    /// configured origin. The original attached it to any absolute URL it was handed
    /// (DEV-NET-3): a path that arrived inside a server message could then carry the token to
    /// another host.
    pub fn request(
        &self,
        method: reqwest::Method,
        path: &str,
    ) -> Result<reqwest::RequestBuilder, NetError> {
        let client = self.reqwest()?;
        let text = self.url(path);
        let url = url::Url::parse(&text)
            .map_err(|e| NetError::Transport(format!("bad URL {text}: {e}")))?;
        let same = self.is_same_origin(&url);
        let mut rb = client.request(method, url);
        if same && let Some(token) = self.bearer() {
            let mut v = reqwest::header::HeaderValue::try_from(format!("Bearer {token}")).map_err(
                |_| NetError::Transport("the bearer is not a valid header value".to_owned()),
            )?;
            v.set_sensitive(true);
            rb = rb.header(reqwest::header::AUTHORIZATION, v);
        }
        Ok(rb)
    }

    /// A request that carries NO credential, for the routes the server answers publicly
    /// (`/arcade/catalog`, `/arcade/allowed-games`, `/auth/oauth/config`).
    pub fn request_public(
        &self,
        method: reqwest::Method,
        path: &str,
    ) -> Result<reqwest::RequestBuilder, NetError> {
        let client = self.reqwest()?;
        let text = self.url(path);
        let url = url::Url::parse(&text)
            .map_err(|e| NetError::Transport(format!("bad URL {text}: {e}")))?;
        Ok(client.request(method, url))
    }

    /// Sends and reads the whole response. Any status is `Ok`; only transport failures are errors.
    pub async fn send(&self, rb: reqwest::RequestBuilder) -> Result<HttpResponse, NetError> {
        let mut resp = rb.send().await.map_err(|e| from_reqwest(&e))?;
        let status = resp.status().as_u16();
        let mut headers = Vec::new();
        for (k, v) in resp.headers() {
            if let Ok(v) = v.to_str() {
                headers.push((k.as_str().to_ascii_lowercase(), v.to_owned()));
            }
        }
        let find = |name: &str| {
            headers
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
        };
        let (etag, content_type, last_modified, cache_control) = (
            find("etag"),
            find("content-type"),
            find("last-modified"),
            find("cache-control"),
        );
        let mut body = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(|e| from_reqwest(&e))? {
            if body.len() + chunk.len() > MAX_BODY_BYTES {
                return Err(NetError::Transport(format!(
                    "the response is larger than {MAX_BODY_BYTES} bytes"
                )));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(HttpResponse {
            status,
            etag,
            content_type,
            last_modified,
            cache_control,
            headers,
            body,
        })
    }

    /// GET `path` with the bearer; returns status, ETag and body. `if_none_match` is sent as is
    /// (the server honours only an exact single validator, http.md 3.11).
    pub async fn get(
        &self,
        path: &str,
        if_none_match: Option<&str>,
    ) -> Result<HttpResponse, NetError> {
        let mut rb = self.request(reqwest::Method::GET, path)?;
        if let Some(v) = if_none_match {
            rb = rb.header(reqwest::header::IF_NONE_MATCH, v);
        }
        self.send(rb).await
    }

    /// POST bytes with headers.
    pub async fn post(
        &self,
        path: &str,
        headers: &[(&str, &str)],
        body: Vec<u8>,
    ) -> Result<HttpResponse, NetError> {
        let mut rb = self.request(reqwest::Method::POST, path)?;
        for (k, v) in headers {
            rb = rb.header(*k, *v);
        }
        self.send(rb.body(body)).await
    }

    /// POST a JSON body (`Content-Type: application/json`).
    pub async fn post_json(
        &self,
        path: &str,
        body: &serde_json::Value,
    ) -> Result<HttpResponse, NetError> {
        let bytes = serde_json::to_vec(body).map_err(|e| NetError::Transport(e.to_string()))?;
        self.post(path, &[("content-type", "application/json")], bytes)
            .await
    }

    /// As [`send`](Self::send) with a total deadline (health probes, sign-out).
    pub async fn send_within(
        &self,
        rb: reqwest::RequestBuilder,
        limit: Duration,
        what: &'static str,
    ) -> Result<HttpResponse, NetError> {
        match tokio::time::timeout(limit, self.send(rb)).await {
            Ok(r) => r,
            Err(_) => Err(NetError::Timeout(what)),
        }
    }
}
