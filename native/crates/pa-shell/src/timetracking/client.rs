//! HTTP client for the TimeTracking REST API (Herrmann & Lenz, v2.29.8; SHELL-46), ported from
//! `desktop/src/timetracking/client.ts`.
//!
//! It is the only code that talks to the user's TimeTracking install and the only code that ever
//! sees their password. Only the "my" endpoints are used. The transport is a trait: the real one
//! is reqwest on the OS trust store (the install is the user's own, shell.md TT-E8, Q-05), the
//! tests' is a script.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use pa_shared::js::number_to_string;
use serde_json::Value;

use super::clock::{Clock, Zone};
use super::dates::{local_day, offset_timestamp, zoned_timestamp};
use super::protocol::{AllowedBooking, Direction};

/// Per-request ceiling, covering the headers and the body.
pub const TIMEOUT: Duration = Duration::from_secs(10);
/// A working-time entry is a few KB; a body past this is refused.
pub const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
/// Recorded as the origin of every booking, so it is distinguishable in TimeTracking.
pub const BOOKING_SOURCE: &str = "APP";

/// What kind of failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TtErrorKind {
    /// 401.
    Auth,
    /// 403.
    Forbidden,
    /// No answer (network, TLS, timeout).
    Network,
    /// Any other non-2xx, or an explanatory message of our own.
    Http,
    /// A 2xx the client cannot read.
    Malformed,
    /// Not a `TimeTrackingError` at all (a URL that does not parse).
    Other,
}

/// `TimeTrackingError`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TtError {
    /// Kind.
    pub kind: TtErrorKind,
    /// Message.
    pub message: String,
    /// HTTP status, when there was one.
    pub status: Option<u16>,
}

impl TtError {
    pub(crate) fn new(kind: TtErrorKind, message: &str, status: Option<u16>) -> TtError {
        TtError {
            kind,
            message: message.to_owned(),
            status,
        }
    }
}

impl std::fmt::Display for TtError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for TtError {}

/// Access and refresh tokens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tokens {
    /// Bearer.
    pub access_token: String,
    /// `''` when the server sent none.
    pub refresh_token: String,
    /// Epoch ms this access token stops being usable.
    pub expires_at: i64,
}

/// The subset of a working-time entry this integration cares about.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkingTimeEntry {
    /// Entry id (a finite JSON number).
    pub id: f64,
    /// `account.id`.
    pub account_id: Option<f64>,
    /// Opening booking type.
    pub first_booking_type: Option<String>,
    /// Closing booking type.
    pub last_booking_type: Option<String>,
    /// ISO beginning.
    pub beginning_date: Option<String>,
    /// ISO ending.
    pub ending_date: Option<String>,
    /// A beginning but no ending: the one currently running.
    pub running: bool,
    /// What the API says may be booked now.
    pub allowed_bookings: Vec<AllowedBooking>,
}

// ---- transport ---------------------------------------------------------------------------------

/// Request method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// GET.
    Get,
    /// POST.
    Post,
    /// PUT.
    Put,
}

impl Method {
    /// `GET`, `POST`, `PUT`.
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Put => "PUT",
        }
    }
}

/// A request as it goes on the wire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TtRequest {
    /// Method.
    pub method: Method,
    /// Absolute URL, query included.
    pub url: String,
    /// `Accept`, `Content-Type` (only with a body) and `Authorization` (only with a token), in
    /// that order.
    pub headers: Vec<(String, String)>,
    /// Body text.
    pub body: Option<String>,
}

/// The answer, as far as the client reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TtResponse {
    /// Status.
    pub status: u16,
    /// `Content-Length` when declared.
    pub content_length: Option<u64>,
    /// The body, read only for a 2xx and never past [`MAX_READ_BYTES`].
    pub body: Vec<u8>,
}

/// UTF-16 length is at most the byte length and at least a third of it, so a body that fits the
/// text cap fits in this many bytes; reading stops one byte past it.
pub const MAX_READ_BYTES: usize = 3 * MAX_BODY_BYTES;

/// A boxed future, so the transport can be a trait object.
pub type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// How a request reaches the server. A failure is the underlying message.
pub trait Transport: Send + Sync {
    /// Sends one request and reads the answer.
    fn send(&self, req: TtRequest) -> BoxFut<'_, Result<TtResponse, String>>;
}

/// reqwest on the OS trust store (rustls with the platform verifier), redirects followed, no
/// retry, no cookie store, a total time limit per request.
pub struct ReqwestTransport {
    client: reqwest::Client,
    timeout: Duration,
}

impl ReqwestTransport {
    /// The production transport with the 10 s limit.
    pub fn new() -> ReqwestTransport {
        ReqwestTransport::with_timeout(TIMEOUT)
    }

    /// The same with another limit (a test's).
    pub fn with_timeout(timeout: Duration) -> ReqwestTransport {
        // Falls back to a default client if the builder cannot make the configured one: an
        // unusable TLS setup then surfaces as a network error on the first request.
        let client = reqwest::Client::builder()
            .user_agent(concat!("pixel-agents-native/", env!("CARGO_PKG_VERSION")))
            .build()
            .unwrap_or_default();
        ReqwestTransport { client, timeout }
    }
}

impl Default for ReqwestTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl Transport for ReqwestTransport {
    fn send(&self, req: TtRequest) -> BoxFut<'_, Result<TtResponse, String>> {
        Box::pin(async move {
            let work = async {
                let method = match req.method {
                    Method::Get => reqwest::Method::GET,
                    Method::Post => reqwest::Method::POST,
                    Method::Put => reqwest::Method::PUT,
                };
                let mut rb = self.client.request(method, &req.url);
                for (k, v) in &req.headers {
                    rb = rb.header(k, v);
                }
                if let Some(b) = req.body {
                    rb = rb.body(b);
                }
                let mut resp = rb.send().await.map_err(|e| chain(&e))?;
                let status = resp.status().as_u16();
                let content_length = resp
                    .headers()
                    .get(reqwest::header::CONTENT_LENGTH)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.trim().parse::<u64>().ok());
                let mut body = Vec::new();
                if resp.status().is_success() {
                    // A declared size past the cap is refused without reading the body.
                    let over = content_length.is_some_and(|n| n > MAX_BODY_BYTES as u64);
                    while !over && let Some(chunk) = resp.chunk().await.map_err(|e| chain(&e))? {
                        body.extend_from_slice(&chunk);
                        if body.len() > MAX_READ_BYTES {
                            break;
                        }
                    }
                }
                Ok(TtResponse {
                    status,
                    content_length,
                    body,
                })
            };
            match tokio::time::timeout(self.timeout, work).await {
                Ok(r) => r,
                Err(_) => Err("The operation was aborted due to timeout".to_owned()),
            }
        })
    }
}

fn chain(e: &(dyn std::error::Error + 'static)) -> String {
    let mut out = e.to_string();
    let mut cur = e.source();
    while let Some(c) = cur {
        let s = c.to_string();
        if !out.contains(&s) {
            out.push_str(": ");
            out.push_str(&s);
        }
        cur = c.source();
    }
    out
}

// ---- the client ----------------------------------------------------------------------------------

/// The API client: a transport, a clock and a zone.
#[derive(Clone)]
pub struct Client {
    transport: Arc<dyn Transport>,
    clock: Arc<dyn Clock>,
    zone: Arc<dyn Zone>,
}

struct Req<'a> {
    method: Method,
    token: Option<&'a str>,
    body: Option<String>,
    query: Vec<(&'a str, String)>,
}

fn jstr(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_owned())
}

fn str_of(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

fn num_of(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64().filter(|f| f.is_finite()),
        _ => None,
    }
}

/// `parseEntry`.
pub fn parse_entry(raw: &Value) -> Option<WorkingTimeEntry> {
    let o = raw.as_object()?;
    let id = num_of(o.get("id"))?;
    let account_id = match o.get("account") {
        Some(Value::Object(a)) => num_of(a.get("id")),
        _ => None,
    };
    let beginning_date = str_of(o.get("beginningDate"));
    let ending_date = str_of(o.get("endingDate"));
    Some(WorkingTimeEntry {
        id,
        account_id,
        first_booking_type: str_of(o.get("firstBookingType")),
        last_booking_type: str_of(o.get("lastBookingType")),
        running: beginning_date.is_some() && ending_date.is_none(),
        beginning_date,
        ending_date,
        allowed_bookings: parse_allowed(o.get("allowedBookings")),
    })
}

/// `parseAllowed`: items that are objects with a non-empty `bookingType`; an unknown direction is
/// `BEGINNING`.
pub fn parse_allowed(raw: Option<&Value>) -> Vec<AllowedBooking> {
    let Some(Value::Array(items)) = raw else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let o = item.as_object()?;
            let booking_type = str_of(o.get("bookingType"))?;
            let direction = if o.get("bookingDirection").and_then(Value::as_str) == Some("ENDING") {
                Direction::Ending
            } else {
                Direction::Beginning
            };
            Some(AllowedBooking {
                booking_type,
                direction,
            })
        })
        .collect()
}

impl Client {
    /// A client.
    pub fn new(
        transport: Arc<dyn Transport>,
        clock: Arc<dyn Clock>,
        zone: Arc<dyn Zone>,
    ) -> Client {
        Client {
            transport,
            clock,
            zone,
        }
    }

    /// The zone dates are written in.
    pub fn zone(&self) -> &Arc<dyn Zone> {
        &self.zone
    }

    /// `request`: URL = base + path with each query pair set (form-urlencoded: a space is `+` and
    /// `: + [ ] /` are percent-encoded), `Accept: application/json`, `Content-Type` only with a
    /// body, `Authorization: Bearer` only with a token; 401, 403 and other failures are typed,
    /// an empty 2xx body is `null`, a body past 2 MiB or not JSON is `malformed`.
    async fn request(&self, base: &str, path: &str, r: Req<'_>) -> Result<Value, TtError> {
        let mut url = url::Url::parse(&format!("{base}{path}"))
            .map_err(|_| TtError::new(TtErrorKind::Other, "invalid URL", None))?;
        if !r.query.is_empty() {
            let mut q = url.query_pairs_mut();
            for (k, v) in &r.query {
                q.append_pair(k, v);
            }
        }
        let mut headers = vec![("Accept".to_owned(), "application/json".to_owned())];
        if r.body.is_some() {
            headers.push(("Content-Type".to_owned(), "application/json".to_owned()));
        }
        if let Some(t) = r.token.filter(|t| !t.is_empty()) {
            headers.push(("Authorization".to_owned(), format!("Bearer {t}")));
        }
        let res = self
            .transport
            .send(TtRequest {
                method: r.method,
                url: url.to_string(),
                headers,
                body: r.body,
            })
            .await
            .map_err(|m| {
                TtError::new(
                    TtErrorKind::Network,
                    if m.is_empty() { "request failed" } else { &m },
                    None,
                )
            })?;
        match res.status {
            401 => return Err(TtError::new(TtErrorKind::Auth, "not authorized", Some(401))),
            403 => {
                return Err(TtError::new(
                    TtErrorKind::Forbidden,
                    "missing permission",
                    Some(403),
                ));
            }
            s if !(200..300).contains(&s) => {
                return Err(TtError::new(
                    TtErrorKind::Http,
                    &format!("HTTP {s}"),
                    Some(s),
                ));
            }
            _ => {}
        }
        // 204 (and an empty 200) are legitimate answers to "is anything running?".
        let too_large = || TtError::new(TtErrorKind::Malformed, "response too large", None);
        if res
            .content_length
            .is_some_and(|n| n > MAX_BODY_BYTES as u64)
        {
            return Err(too_large());
        }
        let text = String::from_utf8_lossy(&res.body);
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        if text.encode_utf16().count() > MAX_BODY_BYTES {
            return Err(too_large());
        }
        if pa_shared::js::trim(text).is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(text)
            .map_err(|_| TtError::new(TtErrorKind::Malformed, "response was not JSON", None))
    }

    fn parse_tokens(&self, raw: &Value) -> Result<Tokens, TtError> {
        let access = str_of(raw.get("access_token")).ok_or_else(|| {
            TtError::new(TtErrorKind::Malformed, "no access token in response", None)
        })?;
        // The documented lifetime is 300 s; renew a little early.
        let expires_in = num_of(raw.get("expires_in")).unwrap_or(300.0);
        let life = (expires_in - 30.0).max(30.0);
        Ok(Tokens {
            access_token: access,
            refresh_token: str_of(raw.get("refresh_token")).unwrap_or_default(),
            expires_at: self.clock.now_ms() + (life * 1000.0) as i64,
        })
    }

    /// Log in with username and password.
    pub async fn authorize(
        &self,
        base: &str,
        username: &str,
        password: &str,
    ) -> Result<Tokens, TtError> {
        let body = format!(
            "{{\"grant_type\":\"password\",\"username\":{},\"password\":{}}}",
            jstr(username),
            jstr(password)
        );
        let raw = self
            .request(
                base,
                "/api/auth/authorize",
                Req {
                    method: Method::Post,
                    token: None,
                    body: Some(body),
                    query: vec![],
                },
            )
            .await?;
        self.parse_tokens(&raw)
    }

    /// Exchange a refresh token for a fresh access token.
    pub async fn refresh(&self, base: &str, refresh_token: &str) -> Result<Tokens, TtError> {
        let body = format!(
            "{{\"grant_type\":\"refresh_token\",\"refresh_token\":{}}}",
            jstr(refresh_token)
        );
        let raw = self
            .request(
                base,
                "/api/auth/authorize",
                Req {
                    method: Method::Post,
                    token: None,
                    body: Some(body),
                    query: vec![],
                },
            )
            .await?;
        self.parse_tokens(&raw)
    }

    /// The authenticated user: its account id and display name.
    pub async fn get_my_user(&self, base: &str, token: &str) -> Result<(f64, String), TtError> {
        let raw = self
            .request(
                base,
                "/api/users/my",
                Req {
                    method: Method::Get,
                    token: Some(token),
                    body: None,
                    query: vec![],
                },
            )
            .await?;
        let id = num_of(raw.get("id"))
            .ok_or_else(|| TtError::new(TtErrorKind::Malformed, "no user id in response", None))?;
        let name = str_of(raw.get("displayName"))
            .or_else(|| str_of(raw.get("userName")))
            .unwrap_or_default();
        Ok((id, name))
    }

    /// The current entry, or `None` when the user has none at all. Also where `allowedBookings`
    /// comes from.
    pub async fn get_current_entry(
        &self,
        base: &str,
        token: &str,
    ) -> Result<Option<WorkingTimeEntry>, TtError> {
        let raw = self
            .request(
                base,
                "/api/working_time/entries/current",
                Req {
                    method: Method::Get,
                    token: Some(token),
                    body: None,
                    query: vec![],
                },
            )
            .await?;
        Ok(parse_entry(&raw))
    }

    /// Every entry of the user that touches the local day of `day_ms`.
    pub async fn get_entries_for_day(
        &self,
        base: &str,
        token: &str,
        day_ms: i64,
    ) -> Result<Vec<WorkingTimeEntry>, TtError> {
        let from = self.zone.start_of_day(day_ms);
        let to = self.zone.at_local_time(day_ms, 23, 59, 59);
        let raw = self
            .request(
                base,
                "/api/working_time/entries",
                Req {
                    method: Method::Get,
                    token: Some(token),
                    body: None,
                    query: vec![
                        ("fromDate", zoned_timestamp(&*self.zone, from)),
                        ("toDate", zoned_timestamp(&*self.zone, to)),
                        ("fromBalanceDate", local_day(&*self.zone, from)),
                        ("toBalanceDate", local_day(&*self.zone, to)),
                    ],
                },
            )
            .await?;
        let Value::Array(items) = raw else {
            return Ok(Vec::new());
        };
        Ok(items.iter().filter_map(parse_entry).collect())
    }

    /// Opens an entry (start work, resume after a break) now.
    pub async fn begin_entry(
        &self,
        base: &str,
        token: &str,
        account_id: f64,
        booking_type: &str,
    ) -> Result<Option<WorkingTimeEntry>, TtError> {
        let at = self.clock.now_ms();
        let body = format!(
            "{{\"accountId\":{},\"beginningDate\":{},\"firstBookingType\":{},\"bookingSourceBegin\":{},\"balanceDay\":{},\"manualBooking\":\"N\"}}",
            number_to_string(account_id),
            jstr(&offset_timestamp(&*self.zone, at)),
            jstr(booking_type),
            jstr(BOOKING_SOURCE),
            jstr(&local_day(&*self.zone, at)),
        );
        let raw = self
            .request(
                base,
                "/api/working_time/entries/my",
                Req {
                    method: Method::Post,
                    token: Some(token),
                    body: Some(body),
                    query: vec![],
                },
            )
            .await?;
        Ok(parse_entry(&raw))
    }

    /// Closes the running entry now (`BREAK` to pause, `LEAVING` to end the day).
    pub async fn complete_entry(
        &self,
        base: &str,
        token: &str,
        entry_id: f64,
        booking_type: &str,
    ) -> Result<Option<WorkingTimeEntry>, TtError> {
        let at = self.clock.now_ms();
        let body = format!(
            "{{\"endingDate\":{},\"lastBookingType\":{},\"bookingSourceEnd\":{}}}",
            jstr(&offset_timestamp(&*self.zone, at)),
            jstr(booking_type),
            jstr(BOOKING_SOURCE),
        );
        let raw = self
            .request(
                base,
                &format!(
                    "/api/working_time/entries/complete/{}/my",
                    number_to_string(entry_id)
                ),
                Req {
                    method: Method::Put,
                    token: Some(token),
                    body: Some(body),
                    query: vec![("adoptWorkingTime", "false".to_owned())],
                },
            )
            .await?;
        Ok(parse_entry(&raw))
    }
}
