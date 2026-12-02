//! The shell side of TimeTracking: tokens, the status cache, the poller and the bookings
//! (SHELL-36..45), ported from `desktop/src/timetracking/service.ts`.
//!
//! The poller runs whenever an account is configured, not only while the clock's panel is open:
//! the point of the status is that other players see it, so it has to stay current while its
//! owner looks elsewhere. The snapshots are the stream pa-app forwards to the room as
//! `workStatus`; neither the renderer nor the pixel-agents server ever holds a credential.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use pa_platform::{AppPaths, SecretStore};
use pa_wire::{ClientMsg, WorkStatus};
use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinHandle;

use super::client::{Client, Tokens, Transport, TtError, TtErrorKind, WorkingTimeEntry};
use super::clock::{Clock, Zone};
use super::dates::parse_time;
use super::protocol::{Booking, Direction, booking_for_action, status_from_entry};
use super::settings::{Credentials, SettingsPatch, SettingsStore, SettingsView};

/// How often a configured account's status is re-read.
pub const POLL_INTERVAL: Duration = Duration::from_secs(60);
/// A cached status younger than this is served as it is (SHELL-44).
pub const CACHE_MAX_AGE_MS: i64 = 60_000;
/// The server blanks a status that was not refreshed for this long; the poll keeps it under.
pub const SERVER_TTL_MS: i64 = 300_000;

/// Which of the buttons the API allows right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Can {
    /// `start`.
    pub start: bool,
    /// `pause`.
    pub pause: bool,
    /// `end`.
    pub end: bool,
}

impl Can {
    /// The flag of one button.
    pub fn of(&self, b: Booking) -> bool {
        match b {
            Booking::Start => self.start,
            Booking::Pause => self.pause,
            Booking::End => self.end,
        }
    }
}

/// `WorkSnapshot`: the derived state the clock shows and the world is told.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkSnapshot {
    /// An account is connected.
    pub configured: bool,
    /// Coarse status.
    pub status: WorkStatus,
    /// Epoch ms the running entry began, no earlier than local midnight.
    pub running_since: Option<i64>,
    /// Today's closed working time, ms.
    pub completed_ms: i64,
    /// The three buttons.
    pub can: Can,
    /// Epoch ms of the last successful read, 0 = never.
    pub as_of: i64,
    /// What went wrong, if the last refresh failed.
    pub error: Option<String>,
}

impl WorkSnapshot {
    /// The empty snapshot (`EMPTY`): not configured.
    pub fn empty() -> WorkSnapshot {
        WorkSnapshot {
            configured: false,
            status: WorkStatus::None,
            running_since: None,
            completed_ms: 0,
            can: Can::default(),
            as_of: 0,
            error: None,
        }
    }

    /// What the room is told (`reportWorkStatus`): the status when configured, `''` otherwise.
    pub fn reported_status(&self) -> WorkStatus {
        if self.configured {
            self.status
        } else {
            WorkStatus::None
        }
    }

    /// The TypeScript's own shape (camelCase), for transcripts and the bridge.
    pub fn to_json(&self) -> Value {
        json!({
            "configured": self.configured,
            "status": self.status.as_str(),
            "runningSince": self.running_since,
            "completedMs": self.completed_ms,
            "can": {"start": self.can.start, "pause": self.can.pause, "end": self.can.end},
            "asOf": self.as_of,
            "error": self.error,
        })
    }
}

impl Default for WorkSnapshot {
    fn default() -> Self {
        WorkSnapshot::empty()
    }
}

/// Everything the service stands on.
#[derive(Clone)]
pub struct Deps {
    /// The state directory.
    pub paths: AppPaths,
    /// The OS secret store.
    pub secrets: Arc<dyn SecretStore>,
    /// The wall clock.
    pub clock: Arc<dyn Clock>,
    /// The local zone.
    pub zone: Arc<dyn Zone>,
    /// How requests reach the install.
    pub transport: Arc<dyn Transport>,
}

#[derive(Clone)]
struct Session {
    tokens: Tokens,
    account_id: f64,
}

struct State {
    session: Option<Session>,
    snapshot: WorkSnapshot,
}

struct Inner {
    store: SettingsStore,
    client: Client,
    clock: Arc<dyn Clock>,
    zone: Arc<dyn Zone>,
    state: Mutex<State>,
    poller: Mutex<Option<JoinHandle<()>>>,
    events: UnboundedSender<WorkSnapshot>,
    rt: Handle,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `describe`: the sentence a failure becomes. `rejected` is what a 401 says.
pub fn describe(err: &TtError, rejected: &str) -> String {
    match err.kind {
        TtErrorKind::Auth => rejected.to_owned(),
        TtErrorKind::Forbidden => {
            "Your TimeTracking account lacks the permission to book its own working time."
                .to_owned()
        }
        TtErrorKind::Network => "Could not reach the TimeTracking server.".to_owned(),
        TtErrorKind::Malformed => "The TimeTracking server sent an unexpected response.".to_owned(),
        TtErrorKind::Http => match err.status {
            Some(s) => format!("TimeTracking returned {s}."),
            None => "TimeTracking returned an error.".to_owned(),
        },
        TtErrorKind::Other => "TimeTracking request failed.".to_owned(),
    }
}

/// The default sentence of a 401 on a stored login (U+2014).
pub const REJECTED_STORED: &str =
    "TimeTracking rejected the stored login \u{2014} re-enter your password.";
/// The sentence of a 401 while saving settings.
pub const REJECTED_ENTERED: &str = "TimeTracking rejected that username or password.";
/// Shown for an address that does not normalise.
pub const BAD_ADDRESS: &str = "Enter the TimeTracking server address as a full http(s) URL.";

/// `completedMsToday`: today's closed entries, each clamped to the 24 h after `day_start` (a fixed
/// 24 hours, so a DST day is 23 or 25 wall hours long but always 24 h): an entry begun yesterday
/// evening contributes only the part after midnight; an entry without both ends is counted live
/// by the clock instead.
pub fn completed_ms_today(zone: &dyn Zone, entries: &[WorkingTimeEntry], day_start: i64) -> i64 {
    let day_end = day_start + 24 * 60 * 60 * 1000;
    let mut total = 0;
    for e in entries {
        let begin = e
            .beginning_date
            .as_deref()
            .and_then(|s| parse_time(zone, s));
        let end = e.ending_date.as_deref().and_then(|s| parse_time(zone, s));
        let (Some(b), Some(en)) = (begin, end) else {
            continue;
        };
        total += (en.min(day_end) - b.max(day_start)).max(0);
    }
    total
}

/// The snapshot a successful read derives (`refreshStatus`'s body).
pub fn derive_snapshot(
    zone: &dyn Zone,
    current: Option<&WorkingTimeEntry>,
    today: &[WorkingTimeEntry],
    day_start: i64,
    now: i64,
) -> WorkSnapshot {
    // `current` is the authority: the only view carrying allowedBookings.
    let running = match current {
        Some(c) if c.running => Some(c),
        _ => today.iter().find(|e| e.running),
    };
    let running_begin = running
        .and_then(|r| r.beginning_date.as_deref())
        .and_then(|s| parse_time(zone, s));
    let allowed = current.map_or(&[][..], |c| c.allowed_bookings.as_slice());
    let basis = running.or(current);
    WorkSnapshot {
        configured: true,
        status: status_from_entry(
            basis.and_then(|e| e.first_booking_type.as_deref()),
            current.and_then(|c| c.last_booking_type.as_deref()),
            running.is_some(),
        ),
        running_since: running_begin.map(|b| b.max(day_start)),
        completed_ms: completed_ms_today(zone, today, day_start),
        can: Can {
            start: booking_for_action(Booking::Start, allowed).is_some(),
            pause: booking_for_action(Booking::Pause, allowed).is_some(),
            end: booking_for_action(Booking::End, allowed).is_some(),
        },
        as_of: now,
        error: None,
    }
}

impl Inner {
    fn publish(&self, next: WorkSnapshot) -> WorkSnapshot {
        lock(&self.state).snapshot = next.clone();
        let _ = self.events.send(next.clone());
        next
    }

    fn snapshot(&self) -> WorkSnapshot {
        lock(&self.state).snapshot.clone()
    }

    /// A usable access token and the account id, logging in or refreshing as needed. Refresh is
    /// tried first and falls back to a full login, so a refresh token that expired overnight
    /// costs one extra request rather than an error.
    async fn ensure_session(&self, cfg: &Credentials) -> Result<Session, TtError> {
        let prior = lock(&self.state).session.clone();
        if let Some(s) = &prior
            && self.clock.now_ms() < s.tokens.expires_at
        {
            return Ok(s.clone());
        }
        let mut tokens = None;
        if let Some(s) = &prior
            && !s.tokens.refresh_token.is_empty()
        {
            tokens = self
                .client
                .refresh(&cfg.base_url, &s.tokens.refresh_token)
                .await
                .ok();
        }
        let tokens = match tokens {
            Some(t) => t,
            None => {
                self.client
                    .authorize(&cfg.base_url, &cfg.username, &cfg.password)
                    .await?
            }
        };
        // The account id is stable, so it is only fetched when we do not have it yet.
        let account_id = match &prior {
            Some(s) => s.account_id,
            None => {
                self.client
                    .get_my_user(&cfg.base_url, &tokens.access_token)
                    .await?
                    .0
            }
        };
        let s = Session { tokens, account_id };
        lock(&self.state).session = Some(s.clone());
        Ok(s)
    }

    /// Runs `f` with a valid session, retrying ONCE on a 401 with a fresh login: covers a token
    /// the server invalidated early. Only `auth` retries.
    async fn with_session<T, F, Fut>(&self, cfg: &Credentials, f: F) -> Result<T, TtError>
    where
        F: Fn(Session) -> Fut,
        Fut: std::future::Future<Output = Result<T, TtError>>,
    {
        let first = match self.ensure_session(cfg).await {
            Ok(s) => f(s).await,
            Err(e) => Err(e),
        };
        match first {
            Err(e) if e.kind == TtErrorKind::Auth => {
                lock(&self.state).session = None;
                f(self.ensure_session(cfg).await?).await
            }
            other => other,
        }
    }

    async fn refresh_status(&self) -> WorkSnapshot {
        let Some(cfg) = self.store.credentials() else {
            lock(&self.state).session = None;
            return self.publish(WorkSnapshot::empty());
        };
        let result = self
            .with_session(&cfg, |s| {
                let cfg = &cfg;
                async move {
                    let token = s.tokens.access_token.as_str();
                    let now = self.clock.now_ms();
                    // Promise.all: both requests go out, whichever fails.
                    let (current, today) = tokio::join!(
                        self.client.get_current_entry(&cfg.base_url, token),
                        self.client.get_entries_for_day(&cfg.base_url, token, now),
                    );
                    let (current, today) = (current?, today?);
                    let day_start = self.zone.start_of_day(self.clock.now_ms());
                    Ok(derive_snapshot(
                        &*self.zone,
                        current.as_ref(),
                        &today,
                        day_start,
                        self.clock.now_ms(),
                    ))
                }
            })
            .await;
        match result {
            Ok(next) => self.publish(next),
            Err(err) => {
                // Keep the last good status but mark it: a VPN blip should stop the clock being
                // trusted, not blank the glyph over everyone's head.
                let mut snap = self.snapshot();
                snap.configured = true;
                snap.error = Some(describe(&err, REJECTED_STORED));
                self.publish(snap)
            }
        }
    }

    /// Runs the poller exactly while an account is configured.
    fn sync_poller(self: &Arc<Self>) {
        let configured = self.store.credentials().is_some();
        let mut poller = lock(&self.poller);
        if configured && poller.is_none() {
            let me = self.clone();
            *poller = Some(self.rt.spawn(async move {
                let mut tick = tokio::time::interval_at(
                    tokio::time::Instant::now() + POLL_INTERVAL,
                    POLL_INTERVAL,
                );
                tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                loop {
                    tick.tick().await;
                    me.refresh_status().await;
                }
            }));
        } else if !configured && let Some(h) = poller.take() {
            h.abort();
        }
    }
}

/// The service: construct it with [`TimeTracking::start`].
pub struct TimeTracking;

impl TimeTracking {
    /// Starts the service: the 60 s poller when an account is configured, and an immediate first
    /// refresh then (its snapshot reaches the returned stream; the clock panel also asks for the
    /// status itself, which is why the first push being missed costs nothing). The stream carries
    /// every refresh, failures and the empty snapshot included.
    pub fn start(rt: &Handle, deps: Deps) -> (TtHandle, UnboundedReceiver<WorkSnapshot>) {
        let (tx, rx) = unbounded_channel();
        let client = Client::new(deps.transport, deps.clock.clone(), deps.zone.clone());
        let inner = Arc::new(Inner {
            store: SettingsStore::new(deps.paths, deps.secrets),
            client,
            clock: deps.clock,
            zone: deps.zone,
            state: Mutex::new(State {
                session: None,
                snapshot: WorkSnapshot::empty(),
            }),
            poller: Mutex::new(None),
            events: tx,
            rt: rt.clone(),
        });
        inner.sync_poller();
        if lock(&inner.poller).is_some() {
            let me = inner.clone();
            rt.spawn(async move {
                me.refresh_status().await;
            });
        }
        (TtHandle { inner }, rx)
    }
}

/// What a saved settings patch answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    /// The view after the save.
    pub view: SettingsView,
    /// The account's display name (the shipped UI ignores it).
    pub display_name: String,
}

/// Control handle. Cheap to clone; every method may be called from any task.
#[derive(Clone)]
pub struct TtHandle {
    inner: Arc<Inner>,
}

impl TtHandle {
    /// `getSettings`.
    pub fn get_settings(&self) -> SettingsView {
        self.inner.store.view()
    }

    /// The last published snapshot.
    pub fn snapshot(&self) -> WorkSnapshot {
        self.inner.snapshot()
    }

    /// `getStatus` (SHELL-44): not configured publishes the empty snapshot; a cache younger than
    /// 60 s with no error is returned as it is, without a publish; anything else refreshes.
    pub async fn get_status(&self) -> WorkSnapshot {
        let i = &self.inner;
        if i.store.credentials().is_none() {
            return i.publish(WorkSnapshot::empty());
        }
        let snap = i.snapshot();
        if snap.as_of > 0
            && i.clock.now_ms() - snap.as_of < CACHE_MAX_AGE_MS
            && snap.error.is_none()
        {
            return snap;
        }
        i.refresh_status().await
    }

    /// Re-reads now and publishes (what the poller does every minute).
    pub async fn refresh(&self) -> WorkSnapshot {
        self.inner.refresh_status().await
    }

    /// `setSettings` (SHELL-36), in the original's exact order. The settings are written BEFORE
    /// the credentials are verified: a failed login leaves the new address and user name on disk
    /// and the old password untouched; the password is stored only after the login succeeded.
    pub async fn set_settings(&self, p: SettingsPatch) -> Result<Saved, String> {
        let i = &self.inner;
        let merged = i.store.load();
        let base_url = p.base_url.clone().unwrap_or(merged.base_url);
        let username = p
            .username
            .as_deref()
            .map_or(merged.username, |u| pa_shared::js::trim(u).to_owned());
        let password = match &p.password {
            Some(pw) => pw.clone(),
            None => i.store.load_password(),
        };
        if base_url.is_empty() {
            return Err(BAD_ADDRESS.to_owned());
        }
        if username.is_empty() {
            return Err("Enter your TimeTracking username.".to_owned());
        }
        if password.is_empty() {
            return Err("Enter your TimeTracking password.".to_owned());
        }
        if p.password.as_deref().is_some_and(|pw| !pw.is_empty()) && !i.store.keychain_available() {
            return Err(
                "This system has no keychain, so the password cannot be stored securely."
                    .to_owned(),
            );
        }
        // Normalised on save; verify against that exact value so what we test is what we store.
        let normalized = i
            .store
            .save(&SettingsPatch {
                base_url: Some(base_url),
                username: Some(username.clone()),
                password: None,
            })
            .map_err(|e| format!("Could not save the settings: {e}"))?
            .base_url;
        if normalized.is_empty() {
            return Err(BAD_ADDRESS.to_owned());
        }
        let display_name = async {
            let tokens = i
                .client
                .authorize(&normalized, &username, &password)
                .await?;
            let (_, name) = i
                .client
                .get_my_user(&normalized, &tokens.access_token)
                .await?;
            Ok::<String, TtError>(name)
        }
        .await
        .map_err(|e| describe(&e, REJECTED_ENTERED))?;
        if let Some(pw) = &p.password {
            i.store.save_password(pw)?;
        }
        lock(&i.state).session = None; // drop tokens minted for the previous credentials
        i.sync_poller();
        i.refresh_status().await;
        Ok(Saved {
            view: i.store.view(),
            display_name,
        })
    }

    /// `disconnect` (SHELL-37): deletes both stores, drops the session, publishes the empty
    /// snapshot and stops the poller.
    pub fn disconnect(&self) -> SettingsView {
        let i = &self.inner;
        i.store.clear();
        lock(&i.state).session = None;
        i.publish(WorkSnapshot::empty());
        i.sync_poller();
        i.store.view()
    }

    /// `book` (SHELL-42, 4.6): re-reads first (a stale cache must never send a booking the
    /// install would reject, and this is where the entry id comes from), then books, then
    /// re-reads again. `Err` carries the sentence to show.
    pub async fn book(&self, action: Booking) -> Result<WorkSnapshot, String> {
        let i = &self.inner;
        let Some(cfg) = i.store.credentials() else {
            return Err("TimeTracking is not configured.".to_owned());
        };
        let before = i.refresh_status().await;
        if let Some(e) = before.error {
            return Err(e);
        }
        let booked = i
            .with_session(&cfg, |s| {
                let cfg = &cfg;
                async move {
                    let token = s.tokens.access_token.as_str();
                    let current = i.client.get_current_entry(&cfg.base_url, token).await?;
                    let allowed = current
                        .as_ref()
                        .map_or(&[][..], |c| c.allowed_bookings.as_slice());
                    let Some(booking) = booking_for_action(action, allowed) else {
                        return Err(TtError::new(
                            TtErrorKind::Http,
                            &format!(
                                "TimeTracking does not allow \"{}\" right now.",
                                action.as_str()
                            ),
                            None,
                        ));
                    };
                    if booking.direction == Direction::Beginning {
                        i.client
                            .begin_entry(&cfg.base_url, token, s.account_id, &booking.booking_type)
                            .await?;
                        return Ok(());
                    }
                    match current {
                        Some(c) if c.running => {
                            i.client
                                .complete_entry(&cfg.base_url, token, c.id, &booking.booking_type)
                                .await?;
                            Ok(())
                        }
                        _ => Err(TtError::new(
                            TtErrorKind::Http,
                            "no open entry to complete",
                            None,
                        )),
                    }
                }
            })
            .await;
        if let Err(err) = booked {
            // A message of our own (and a bare "HTTP 500") is shown verbatim; anything else goes
            // through describe().
            return Err(if err.kind == TtErrorKind::Http {
                err.message
            } else {
                describe(&err, REJECTED_STORED)
            });
        }
        Ok(i.refresh_status().await)
    }

    /// `book` for an action named by something less trusted than our own code (the bridge's
    /// `ttBook`): anything but `start`, `pause` or `end` is `Unknown action.`.
    pub async fn book_named(&self, action: &str) -> Result<WorkSnapshot, String> {
        match Booking::parse(action) {
            Some(b) => self.book(b).await,
            None => Err("Unknown action.".to_owned()),
        }
    }

    /// `shutdownTimeTracking` (quit step 2): stops the poller and drops the session.
    pub fn shutdown(&self) {
        if let Some(h) = lock(&self.inner.poller).take() {
            h.abort();
        }
        lock(&self.inner.state).session = None;
    }

    /// Whether the poller runs (it does exactly while an account is configured).
    pub fn polling(&self) -> bool {
        lock(&self.inner.poller).is_some()
    }

    /// The `workStatus` message for the last snapshot: `''` when not configured. The heartbeat
    /// is every snapshot, with no de-duplication.
    pub fn heartbeat(&self) -> ClientMsg {
        ClientMsg::WorkStatus(self.inner.snapshot().reported_status())
    }

    /// The re-send after every (re)connect of a room: only when the status is non-empty (the
    /// server's default is `''`, so an empty one is never re-sent, WIRE-31).
    pub fn heartbeat_on_connect(&self) -> Option<ClientMsg> {
        let s = self.inner.snapshot().reported_status();
        (s != WorkStatus::None).then_some(ClientMsg::WorkStatus(s))
    }
}
