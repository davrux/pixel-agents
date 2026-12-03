//! TimeTracking's I/O, desktop only: the port of desktop/src/timetracking/{client,service,
//! settings}.ts, which ran in Electron's main process.
//!
//! The boundary is the same: this process is the only part of the system that talks to the
//! user's TimeTracking install and the only one that holds the credential. The server address and
//! username live in `<config dir>/pixel-agents-rs/timetracking.json`; the password lives in the
//! OS keychain — the Secret Service through `secret-tool` on Linux, the login keychain through
//! `security` on macOS — and is never written anywhere in plain text. Without a keychain the
//! clock says so and stores nothing (Windows has no such CLI, so it is "no keychain" there for
//! now). The pixel-agents server only ever learns the coarse status.
//!
//! Every function here blocks; callers run them on the IO pool.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use chrono::{DateTime, Local, TimeZone};
use serde_json::{Value, json};

use crate::model::encode_uri_component;
use crate::tt_model::{
    self, AllowedBooking, Entry, SettingsView, Snapshot, WorkAction, booking_for_action, normalize_base_url,
    status_from_entry,
};

/// Per-request ceiling: a corporate box on a VPN may be slow, the poller ticks every 60 s.
const TIMEOUT: Duration = Duration::from_secs(10);
/// A working-time entry is a few KB; refuse to buffer a broken body.
const MAX_BODY: u64 = 2 * 1024 * 1024;
/// Recorded as the origin of every booking we make.
const BOOKING_SOURCE: &str = "APP";
/// How often a configured account's status is re-read.
pub const POLL_INTERVAL_MS: i64 = 60_000;
const KEYCHAIN_SERVICE: &str = "pixel-agents-timetracking";
const KEYCHAIN_ACCOUNT: &str = "password";

// ----------------------------------------------------------------------------------------------
// Settings and the keychain

fn config_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let base = if cfg!(target_os = "macos") {
        home.map(|h| h.join("Library/Application Support"))
    } else if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| home.map(|h| h.join(".config")))
    };
    base.map(|b| b.join("pixel-agents-rs"))
}

fn settings_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("timetracking.json"))
}

/// `(baseUrl, username)` as stored, normalised on read.
pub fn load_settings() -> (String, String) {
    let Some(raw) = settings_path().and_then(|p| std::fs::read_to_string(p).ok()) else {
        return Default::default();
    };
    let v: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("");
    (
        normalize_base_url(s("baseUrl")),
        s("username").chars().take(200).collect(),
    )
}

fn save_settings(base_url: &str, username: &str) -> Result<(String, String), String> {
    let next = (
        normalize_base_url(base_url),
        username.trim().chars().take(200).collect::<String>(),
    );
    let path = settings_path().ok_or("no configuration directory")?;
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, json!({ "baseUrl": next.0, "username": next.1 }).to_string()).map_err(|e| e.to_string())?;
    Ok(next)
}

fn on_path(bin: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(bin).is_file()))
}

/// Whether a password can be stored safely on this machine.
pub fn keychain_available() -> bool {
    if cfg!(target_os = "macos") {
        on_path("security")
    } else if cfg!(unix) {
        on_path("secret-tool")
    } else {
        false
    }
}

fn run_with_stdin(cmd: &mut Command, input: &str) -> Option<String> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    if let Some(mut s) = child.stdin.take() {
        let _ = s.write_all(input.as_bytes());
    }
    let mut out = String::new();
    if let Some(mut o) = child.stdout.take() {
        let _ = o.read_to_string(&mut out);
    }
    child.wait().ok()?.success().then_some(out)
}

/// The stored password, or `''` (none, no keychain, or unreadable — the user re-enters it).
pub fn load_password() -> String {
    if !keychain_available() {
        return String::new();
    }
    let out = if cfg!(target_os = "macos") {
        run_with_stdin(
            Command::new("security").args([
                "find-generic-password",
                "-s",
                KEYCHAIN_SERVICE,
                "-a",
                KEYCHAIN_ACCOUNT,
                "-w",
            ]),
            "",
        )
    } else {
        run_with_stdin(
            Command::new("secret-tool").args(["lookup", "service", KEYCHAIN_SERVICE, "account", KEYCHAIN_ACCOUNT]),
            "",
        )
    };
    out.map(|s| s.trim_end_matches(['\r', '\n']).to_owned())
        .unwrap_or_default()
}

/// Store (or with `''` clear) the password. Refuses outright without a keychain: never plaintext.
/// The password goes over stdin, never on a command line another process could read.
fn save_password(password: &str) -> Result<(), String> {
    if password.is_empty() {
        clear_password();
        return Ok(());
    }
    if !keychain_available() {
        return Err("This system has no keychain, so the password cannot be stored securely.".into());
    }
    let ok = if cfg!(target_os = "macos") {
        let quote = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
        let line = format!(
            "add-generic-password -U -s {} -a {} -w {}\n",
            quote(KEYCHAIN_SERVICE),
            quote(KEYCHAIN_ACCOUNT),
            quote(password)
        );
        run_with_stdin(Command::new("security").arg("-i"), &line).is_some()
    } else {
        run_with_stdin(
            Command::new("secret-tool").args([
                "store",
                "--label=pixel-agents TimeTracking",
                "service",
                KEYCHAIN_SERVICE,
                "account",
                KEYCHAIN_ACCOUNT,
            ]),
            password,
        )
        .is_some()
    };
    if ok {
        Ok(())
    } else {
        Err("The keychain refused to store the password.".into())
    }
}

fn clear_password() {
    if !keychain_available() {
        return;
    }
    let _ = if cfg!(target_os = "macos") {
        run_with_stdin(
            Command::new("security").args([
                "delete-generic-password",
                "-s",
                KEYCHAIN_SERVICE,
                "-a",
                KEYCHAIN_ACCOUNT,
            ]),
            "",
        )
    } else {
        run_with_stdin(
            Command::new("secret-tool").args(["clear", "service", KEYCHAIN_SERVICE, "account", KEYCHAIN_ACCOUNT]),
            "",
        )
    };
}

pub fn settings_view() -> SettingsView {
    let (base_url, username) = load_settings();
    let has_password = !load_password().is_empty();
    SettingsView {
        configured: !base_url.is_empty() && !username.is_empty() && has_password,
        base_url,
        username,
        has_password,
        keychain_available: keychain_available(),
    }
}

// ----------------------------------------------------------------------------------------------
// The REST client (Herrmann & Lenz TimeTracking, "my" endpoints only)

#[derive(Debug, Clone, PartialEq)]
pub enum TtError {
    Auth,
    Forbidden,
    Network(String),
    Http(Option<u16>, String),
    Malformed(&'static str),
}

/// `2017-01-08T17:00:00+01:00` in local time — the request-body format.
pub fn offset_timestamp(d: &DateTime<Local>) -> String {
    d.format("%Y-%m-%dT%H:%M:%S%:z").to_string()
}

/// The same instant with the IANA zone appended — the query-parameter format.
fn zoned_timestamp(d: &DateTime<Local>) -> String {
    let zone = iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".into());
    format!("{}[{zone}]", offset_timestamp(d))
}

fn local_day(d: &DateTime<Local>) -> String {
    d.format("%Y-%m-%d").to_string()
}

/// An entry's timestamp → epoch ms (accepts a trailing `[Zone]` and fractional seconds).
pub fn parse_time(s: Option<&str>) -> Option<i64> {
    let s = s?;
    let s = s.split('[').next().unwrap_or(s);
    DateTime::parse_from_rfc3339(s)
        .or_else(|_| DateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f%z"))
        .ok()
        .map(|d| d.timestamp_millis())
}

fn request(
    base: &str,
    path: &str,
    method: &str,
    token: Option<&str>,
    query: &[(&str, String)],
    body: Option<Value>,
) -> Result<Value, TtError> {
    let mut url = format!("{base}{path}");
    for (i, (k, v)) in query.iter().enumerate() {
        url.push(if i == 0 { '?' } else { '&' });
        url.push_str(&format!("{}={}", encode_uri_component(k), encode_uri_component(v)));
    }
    let agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(TIMEOUT))
        .build()
        .new_agent();
    let auth = token.map(|t| format!("Bearer {t}"));
    macro_rules! decorate {
        ($r:expr) => {{
            let mut r = $r.header("Accept", "application/json");
            if let Some(a) = &auth {
                r = r.header("Authorization", a);
            }
            r
        }};
    }
    let res = match (method, body) {
        ("GET", _) => decorate!(agent.get(&url)).call(),
        ("PUT", b) => decorate!(agent.put(&url))
            .header("Content-Type", "application/json")
            .send(b.unwrap_or(Value::Null).to_string()),
        (_, b) => decorate!(agent.post(&url))
            .header("Content-Type", "application/json")
            .send(b.unwrap_or(Value::Null).to_string()),
    };
    let resp = res.map_err(|e| TtError::Network(e.to_string()))?;
    let status = resp.status().as_u16();
    match status {
        401 => return Err(TtError::Auth),
        403 => return Err(TtError::Forbidden),
        s if !(200..300).contains(&s) => return Err(TtError::Http(Some(s), format!("HTTP {s}"))),
        _ => {}
    }
    let mut text = String::new();
    resp.into_body()
        .into_reader()
        .take(MAX_BODY + 1)
        .read_to_string(&mut text)
        .map_err(|_| TtError::Malformed("response was not text"))?;
    if text.len() as u64 > MAX_BODY {
        return Err(TtError::Malformed("response too large"));
    }
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&text).map_err(|_| TtError::Malformed("response was not JSON"))
}

struct Tokens {
    access: String,
    refresh: String,
    expires_at: i64,
}

fn parse_tokens(raw: &Value) -> Result<Tokens, TtError> {
    let access = raw
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or(TtError::Malformed("no access token in response"))?;
    // Documented lifetime 300 s; renew a little early so no request races the expiry.
    let expires_in = raw.get("expires_in").and_then(Value::as_f64).unwrap_or(300.0);
    Ok(Tokens {
        access: access.to_owned(),
        refresh: raw
            .get("refresh_token")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        expires_at: now_ms() + ((expires_in - 30.0).max(30.0) * 1000.0) as i64,
    })
}

fn authorize(base: &str, username: &str, password: &str) -> Result<Tokens, TtError> {
    let body = json!({ "grant_type": "password", "username": username, "password": password });
    parse_tokens(&request(base, "/api/auth/authorize", "POST", None, &[], Some(body))?)
}

fn refresh(base: &str, refresh_token: &str) -> Result<Tokens, TtError> {
    let body = json!({ "grant_type": "refresh_token", "refresh_token": refresh_token });
    parse_tokens(&request(base, "/api/auth/authorize", "POST", None, &[], Some(body))?)
}

fn my_user(base: &str, token: &str) -> Result<(i64, String), TtError> {
    let raw = request(base, "/api/users/my", "GET", Some(token), &[], None)?;
    let id = raw
        .get("id")
        .and_then(Value::as_f64)
        .ok_or(TtError::Malformed("no user id in response"))? as i64;
    let name = ["displayName", "userName"]
        .iter()
        .find_map(|k| raw.get(*k).and_then(Value::as_str).filter(|s| !s.is_empty()))
        .unwrap_or("")
        .to_owned();
    Ok((id, name))
}

fn current_entry(base: &str, token: &str) -> Result<Option<Entry>, TtError> {
    Ok(tt_model::parse_entry(&request(
        base,
        "/api/working_time/entries/current",
        "GET",
        Some(token),
        &[],
        None,
    )?))
}

fn entries_for_today(base: &str, token: &str) -> Result<Vec<Entry>, TtError> {
    let today = Local::now().date_naive();
    let from = Local
        .from_local_datetime(&today.and_hms_opt(0, 0, 0).expect("valid"))
        .earliest()
        .unwrap_or_else(Local::now);
    let to = Local
        .from_local_datetime(&today.and_hms_opt(23, 59, 59).expect("valid"))
        .latest()
        .unwrap_or_else(Local::now);
    let raw = request(
        base,
        "/api/working_time/entries",
        "GET",
        Some(token),
        &[
            ("fromDate", zoned_timestamp(&from)),
            ("toDate", zoned_timestamp(&to)),
            ("fromBalanceDate", local_day(&from)),
            ("toBalanceDate", local_day(&to)),
        ],
        None,
    )?;
    Ok(raw
        .as_array()
        .map(|a| a.iter().filter_map(tt_model::parse_entry).collect())
        .unwrap_or_default())
}

fn begin_entry(base: &str, token: &str, account_id: i64, booking: &AllowedBooking) -> Result<(), TtError> {
    let at = Local::now();
    let body = json!({
        "accountId": account_id, "beginningDate": offset_timestamp(&at), "firstBookingType": booking.booking_type,
        "bookingSourceBegin": BOOKING_SOURCE, "balanceDay": local_day(&at), "manualBooking": "N",
    });
    request(
        base,
        "/api/working_time/entries/my",
        "POST",
        Some(token),
        &[],
        Some(body),
    )
    .map(|_| ())
}

fn complete_entry(base: &str, token: &str, entry_id: i64, booking: &AllowedBooking) -> Result<(), TtError> {
    let body = json!({
        "endingDate": offset_timestamp(&Local::now()), "lastBookingType": booking.booking_type,
        "bookingSourceEnd": BOOKING_SOURCE,
    });
    request(
        base,
        &format!("/api/working_time/entries/complete/{entry_id}/my"),
        "PUT",
        Some(token),
        &[("adoptWorkingTime", "false".into())],
        Some(body),
    )
    .map(|_| ())
}

fn describe(err: &TtError, rejected: &str) -> String {
    match err {
        TtError::Auth => rejected.to_owned(),
        TtError::Forbidden => "Your TimeTracking account lacks the permission to book its own working time.".into(),
        TtError::Network(_) => "Could not reach the TimeTracking server.".into(),
        TtError::Malformed(_) => "The TimeTracking server sent an unexpected response.".into(),
        TtError::Http(s, _) => format!(
            "TimeTracking returned {}.",
            s.map_or_else(|| "an error".to_owned(), |s| s.to_string())
        ),
    }
}

const REJECTED_STORED: &str = "TimeTracking rejected the stored login \u{2014} re-enter your password.";

pub fn now_ms() -> i64 {
    Local::now().timestamp_millis()
}

fn start_of_today() -> i64 {
    let today = Local::now().date_naive();
    Local
        .from_local_datetime(&today.and_hms_opt(0, 0, 0).expect("valid"))
        .earliest()
        .map_or_else(now_ms, |d| d.timestamp_millis())
}

// ----------------------------------------------------------------------------------------------
// The service (service.ts): tokens, the status cache, the bookings

struct Session {
    tokens: Tokens,
    account_id: i64,
}

struct Config {
    base: String,
    username: String,
    password: String,
}

/// The process-wide TimeTracking state; callers hold it behind a mutex.
#[derive(Default)]
pub struct Service {
    session: Option<Session>,
    pub snapshot: Snapshot,
}

fn config() -> Option<Config> {
    let (base, username) = load_settings();
    if base.is_empty() || username.is_empty() {
        return None;
    }
    let password = load_password();
    (!password.is_empty()).then_some(Config {
        base,
        username,
        password,
    })
}

impl Service {
    /// A usable token and the account id, refreshing first and falling back to a full login.
    fn ensure_session(&mut self, cfg: &Config) -> Result<(String, i64), TtError> {
        if let Some(s) = &self.session
            && now_ms() < s.tokens.expires_at
        {
            return Ok((s.tokens.access.clone(), s.account_id));
        }
        let mut tokens = None;
        if let Some(s) = &self.session
            && !s.tokens.refresh.is_empty()
        {
            tokens = refresh(&cfg.base, &s.tokens.refresh).ok();
        }
        let tokens = match tokens {
            Some(t) => t,
            None => authorize(&cfg.base, &cfg.username, &cfg.password)?,
        };
        let account_id = match &self.session {
            Some(s) => s.account_id,
            None => my_user(&cfg.base, &tokens.access)?.0,
        };
        let access = tokens.access.clone();
        self.session = Some(Session { tokens, account_id });
        Ok((access, account_id))
    }

    /// Run `f` with a valid token, once more after a fresh login on a 401.
    fn with_session<T>(&mut self, cfg: &Config, f: impl Fn(&str, i64) -> Result<T, TtError>) -> Result<T, TtError> {
        let (token, account) = self.ensure_session(cfg)?;
        match f(&token, account) {
            Err(TtError::Auth) => {
                self.session = None;
                let (token, account) = self.ensure_session(cfg)?;
                f(&token, account)
            }
            r => r,
        }
    }

    /// Re-read the account's state (`refreshStatus`). A failure keeps the last good status but
    /// marks it, so a VPN blip stops the clock being trusted without blanking the glyph.
    pub fn refresh_status(&mut self) -> Snapshot {
        let Some(cfg) = config() else {
            self.session = None;
            self.snapshot = Snapshot::default();
            return self.snapshot.clone();
        };
        let r = self.with_session(&cfg, |token, _| {
            let current = current_entry(&cfg.base, token)?;
            let today = entries_for_today(&cfg.base, token)?;
            Ok((current, today))
        });
        self.snapshot = match r {
            Ok((current, today)) => {
                let day_start = start_of_today();
                let running = match &current {
                    Some(c) if c.running => Some(c.clone()),
                    _ => today.iter().find(|e| e.running).cloned(),
                };
                let running_begin = running.as_ref().and_then(|r| parse_time(r.beginning_date.as_deref()));
                let allowed = current.as_ref().map(|c| c.allowed.clone()).unwrap_or_default();
                let times: Vec<_> = today
                    .iter()
                    .map(|e| {
                        (
                            parse_time(e.beginning_date.as_deref()),
                            parse_time(e.ending_date.as_deref()),
                        )
                    })
                    .collect();
                let first = running
                    .as_ref()
                    .or(current.as_ref())
                    .and_then(|e| e.first_booking_type.clone());
                Snapshot {
                    configured: true,
                    status: status_from_entry(
                        first.as_deref(),
                        current.as_ref().and_then(|c| c.last_booking_type.as_deref()),
                        running.is_some(),
                    ),
                    running_since: running_begin.map(|b| b.max(day_start)),
                    completed_ms: tt_model::completed_ms_today(&times, day_start),
                    can: WorkAction::ALL.map(|a| booking_for_action(a, &allowed).is_some()),
                    as_of: now_ms(),
                    error: None,
                }
            }
            Err(e) => Snapshot {
                configured: true,
                error: Some(describe(&e, REJECTED_STORED)),
                ..self.snapshot.clone()
            },
        };
        self.snapshot.clone()
    }

    /// The cache while fresh, else a refresh (`ttGetStatus`).
    pub fn status(&mut self) -> Snapshot {
        if config().is_none() {
            self.snapshot = Snapshot::default();
            return self.snapshot.clone();
        }
        let s = &self.snapshot;
        if s.as_of > 0 && now_ms() - s.as_of < POLL_INTERVAL_MS && s.error.is_none() {
            return s.clone();
        }
        self.refresh_status()
    }

    /// A button (`ttBook`): re-read first (a stale cache must never send a booking the install
    /// would reject), then book what the API allows right now.
    pub fn book(&mut self, action: WorkAction) -> Result<Snapshot, String> {
        let Some(cfg) = config() else {
            return Err("TimeTracking is not configured.".into());
        };
        let before = self.refresh_status();
        if let Some(e) = before.error {
            return Err(e);
        }
        let r = self.with_session(&cfg, |token, account| {
            let current = current_entry(&cfg.base, token)?;
            let allowed = current.as_ref().map(|c| c.allowed.clone()).unwrap_or_default();
            let booking = booking_for_action(action, &allowed).ok_or_else(|| {
                TtError::Http(
                    None,
                    format!("TimeTracking does not allow \"{}\" right now.", action.as_str()),
                )
            })?;
            if booking.beginning {
                return begin_entry(&cfg.base, token, account, &booking);
            }
            match current {
                Some(c) if c.running => complete_entry(&cfg.base, token, c.id, &booking),
                _ => Err(TtError::Http(None, "no open entry to complete".into())),
            }
        });
        match r {
            Ok(()) => Ok(self.refresh_status()),
            Err(TtError::Http(None, m)) => Err(m),
            Err(e) => Err(describe(&e, REJECTED_STORED)),
        }
    }

    /// Validate against the real server BEFORE storing the password (`ttSetSettings`). A blank
    /// password with one already stored means "keep it".
    pub fn set_settings(
        &mut self,
        base_url: &str,
        username: &str,
        password: Option<&str>,
    ) -> Result<SettingsView, String> {
        let username = username.trim();
        let new_password = password.filter(|p| !p.is_empty());
        let pw = match new_password {
            Some(p) => p.to_owned(),
            None => load_password(),
        };
        let bad_url = "Enter the TimeTracking server address as a full http(s) URL.";
        if base_url.trim().is_empty() {
            return Err(bad_url.into());
        }
        if username.is_empty() {
            return Err("Enter your TimeTracking username.".into());
        }
        if pw.is_empty() {
            return Err("Enter your TimeTracking password.".into());
        }
        if new_password.is_some() && !keychain_available() {
            return Err("This system has no keychain, so the password cannot be stored securely.".into());
        }
        let (normalized, _) = save_settings(base_url, username)?;
        if normalized.is_empty() {
            return Err(bad_url.into());
        }
        let tokens = authorize(&normalized, username, &pw)
            .map_err(|e| describe(&e, "TimeTracking rejected that username or password."))?;
        my_user(&normalized, &tokens.access)
            .map_err(|e| describe(&e, "TimeTracking rejected that username or password."))?;
        if let Some(p) = new_password {
            save_password(p)?;
        }
        self.session = None;
        self.refresh_status();
        Ok(settings_view())
    }

    /// Forget everything (`ttDisconnect`).
    pub fn disconnect(&mut self) -> SettingsView {
        clear_password();
        if let Some(p) = settings_path() {
            let _ = std::fs::remove_file(p);
        }
        self.session = None;
        self.snapshot = Snapshot::default();
        settings_view()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps() {
        let d = Local.with_ymd_and_hms(2026, 1, 8, 17, 0, 0).single().unwrap();
        let s = offset_timestamp(&d);
        assert!(s.starts_with("2026-01-08T17:00:00"), "{s}");
        assert_eq!(parse_time(Some(&s)), Some(d.timestamp_millis()));
        assert_eq!(
            parse_time(Some("2017-01-08T17:00:00+01:00[Europe/Berlin]")),
            Some(1_483_891_200_000)
        );
        assert_eq!(
            parse_time(Some("2017-01-08T17:00:00.500+0100")),
            Some(1_483_891_200_500)
        );
        assert_eq!(parse_time(Some("garbage")), None);
        assert!(zoned_timestamp(&d).ends_with(']'));
    }

    #[test]
    fn errors_read_like_the_desktop_app() {
        assert_eq!(describe(&TtError::Auth, "x"), "x");
        assert_eq!(
            describe(&TtError::Http(Some(500), String::new()), "x"),
            "TimeTracking returned 500."
        );
        assert_eq!(
            describe(&TtError::Network("e".into()), "x"),
            "Could not reach the TimeTracking server."
        );
    }
}
