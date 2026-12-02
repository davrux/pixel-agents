//! SHELL-43, SHELL-44, SHELL-48 under a fake clock: the 60 s poller, the `getStatus` cache rule, the
//! `workStatus` heartbeat that keeps the server's 5 minute TTL alive, the re-send after a
//! reconnect, and how many times the server is told per booking (3 for a booking, 2 for a refused
//! one: shell.md 4.8 correction).
//!
//! Time is tokio's paused clock plus a [`ManualClock`] moved in lockstep; the transport is a
//! function, so no real I/O can make the paused clock jump.
#![allow(missing_docs)]

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use pa_platform::{AppPaths, SecretStore};
use pa_shell::timetracking::client::{BoxFut, Transport, TtRequest, TtResponse};
use pa_shell::timetracking::panel::PanelIntent;
use pa_shell::timetracking::service::{CACHE_MAX_AGE_MS, POLL_INTERVAL, SERVER_TTL_MS};
use pa_shell::timetracking::settings::PASSWORD_KEY;
use pa_shell::timetracking::{
    Booking, ClockPanel, Deps, JiffZone, ManualClock, TimeTracking, TtHandle, WorkSnapshot,
};
use pa_wire::{ClientMsg, WorkStatus};
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;

/// Answers every request of a happy install; `current` decides what the current entry is.
struct Install {
    requests: AtomicUsize,
    log: Mutex<Vec<(String, Option<String>)>>,
    fail: Mutex<bool>,
    running: Mutex<bool>,
}

impl Install {
    fn new() -> Arc<Install> {
        Arc::new(Install {
            requests: AtomicUsize::new(0),
            log: Mutex::default(),
            fail: Mutex::new(false),
            running: Mutex::new(true),
        })
    }
}

struct Via(Arc<Install>);

impl Transport for Via {
    fn send(&self, req: TtRequest) -> BoxFut<'_, Result<TtResponse, String>> {
        self.0.requests.fetch_add(1, Ordering::SeqCst);
        self.0.log.lock().unwrap().push((
            url::Url::parse(&req.url).unwrap().path().to_owned(),
            req.body.clone(),
        ));
        let fail = *self.0.fail.lock().unwrap();
        let running = *self.0.running.lock().unwrap();
        Box::pin(async move {
            if fail {
                return Err("fetch failed".to_owned());
            }
            let path = url::Url::parse(&req.url).unwrap().path().to_owned();
            let body: Value = match path.as_str() {
                "/api/auth/authorize" => {
                    json!({"access_token": "AT", "refresh_token": "RT", "expires_in": 300})
                }
                "/api/users/my" => json!({"id": 42, "displayName": "Eve"}),
                "/api/working_time/entries/current" if running => json!({
                    "id": 7, "firstBookingType": "COMING", "beginningDate": "2024-03-13T07:00:00Z",
                    "allowedBookings": [{"bookingType": "BREAK", "bookingDirection": "ENDING"}]}),
                "/api/working_time/entries/current" => json!({
                    "id": 7, "firstBookingType": "COMING", "lastBookingType": "BREAK",
                    "beginningDate": "2024-03-13T07:00:00Z", "endingDate": "2024-03-13T09:00:00Z",
                    "allowedBookings": [{"bookingType": "COMING", "bookingDirection": "BEGINNING"}]}),
                "/api/working_time/entries" => json!([]),
                "/api/working_time/entries/my" | "/api/working_time/entries/complete/7/my" => {
                    json!({"id": 7})
                }
                other => panic!("unexpected {other}"),
            };
            Ok(TtResponse {
                status: 200,
                content_length: None,
                body: serde_json::to_vec(&body).unwrap(),
            })
        })
    }
}

const T0: i64 = 1_710_331_200_000; // 2024-03-13T12:00:00Z

struct Rig {
    h: TtHandle,
    rx: UnboundedReceiver<WorkSnapshot>,
    clock: Arc<ManualClock>,
    install: Arc<Install>,
    paths: AppPaths,
}

fn rig(configured: bool) -> Rig {
    let paths = temp_paths("hb");
    let secrets = MemSecrets::new(true);
    if configured {
        std::fs::write(
            paths.data_dir.join("timetracking.json"),
            r#"{"baseUrl":"https://tt.example.com","username":"eve"}"#,
        )
        .unwrap();
        secrets.set(PASSWORD_KEY, "secret").unwrap();
    }
    let install = Install::new();
    let clock = Arc::new(ManualClock::new(T0));
    let (h, rx) = TimeTracking::start(
        &tokio::runtime::Handle::current(),
        Deps {
            paths: paths.clone(),
            secrets,
            clock: clock.clone(),
            zone: Arc::new(JiffZone::utc()),
            transport: Arc::new(Via(install.clone())),
        },
    );
    Rig {
        h,
        rx,
        clock,
        install,
        paths,
    }
}

impl Rig {
    /// Moves both clocks forward.
    async fn advance(&self, d: Duration) {
        self.clock.advance(i64::try_from(d.as_millis()).unwrap());
        tokio::time::advance(d).await;
    }
    fn drain(&mut self) -> Vec<WorkSnapshot> {
        let mut v = Vec::new();
        while let Ok(s) = self.rx.try_recv() {
            v.push(s);
        }
        v
    }
    async fn next(&mut self) -> WorkSnapshot {
        self.rx.recv().await.expect("a snapshot")
    }
}

fn status_of(m: &ClientMsg) -> WorkStatus {
    match m {
        ClientMsg::WorkStatus(s) => *s,
        other => panic!("not a workStatus: {other:?}"),
    }
}

#[tokio::test(start_paused = true)]
async fn shell_43_poller_beats_every_60s_and_stays_under_the_server_ttl() {
    let mut r = rig(true);
    // Immediate first refresh at start, with no window and no user action.
    let first = r.next().await;
    assert_eq!(first.status, WorkStatus::Working);
    assert!(r.h.polling());
    let mut at = vec![r.clock.now_ms_()];
    // Ten minutes of ticks: one snapshot per 60 s, each of which is a `workStatus` send.
    for _ in 0..10 {
        r.advance(POLL_INTERVAL).await;
        let s = r.next().await;
        assert_eq!(s.as_of, r.clock.now_ms_());
        assert_eq!(status_of(&r.h.heartbeat()), WorkStatus::Working);
        at.push(r.clock.now_ms_());
    }
    assert_eq!(at.len(), 11);
    let gaps: Vec<i64> = at.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(gaps.iter().all(|g| *g == 60_000), "{gaps:?}");
    assert!(gaps.iter().all(|g| *g < SERVER_TTL_MS));
    // No tick in between: nothing arrives while less than a period passes.
    r.advance(Duration::from_secs(59)).await;
    tokio::task::yield_now().await;
    assert!(r.drain().is_empty());
}

#[tokio::test(start_paused = true)]
async fn shell_48_reconnect_resends_only_a_non_empty_status() {
    let mut r = rig(false);
    // Nothing configured: nothing to say, and nothing to re-send.
    tokio::time::sleep(Duration::from_millis(1)).await;
    assert_eq!(r.h.heartbeat_on_connect(), None);
    assert_eq!(status_of(&r.h.heartbeat()), WorkStatus::None);
    assert!(!r.h.polling());
    assert!(r.drain().is_empty());
    // An account appears (settings saved through the service): the status exists and is re-sent.
    let saved =
        r.h.set_settings(pa_shell::timetracking::SettingsPatch {
            base_url: Some("https://tt.example.com".into()),
            username: Some("eve".into()),
            password: Some("secret".into()),
        })
        .await
        .unwrap();
    assert!(saved.view.configured);
    assert!(r.h.polling());
    assert_eq!(
        r.h.heartbeat_on_connect(),
        Some(ClientMsg::WorkStatus(WorkStatus::Working))
    );
    // An error keeps the last good status, so a VPN outage does not blank the glyph.
    *r.install.fail.lock().unwrap() = true;
    r.drain();
    r.advance(POLL_INTERVAL).await;
    let failed = r.next().await;
    assert!(failed.error.is_some());
    assert_eq!(failed.status, WorkStatus::Working);
    assert_eq!(
        r.h.heartbeat_on_connect(),
        Some(ClientMsg::WorkStatus(WorkStatus::Working))
    );
    // Disconnecting empties it, stops the poller, and an empty status is never re-sent.
    r.h.disconnect();
    assert_eq!(r.h.heartbeat_on_connect(), None);
    assert_eq!(status_of(&r.h.heartbeat()), WorkStatus::None);
    assert!(!r.h.polling());
    r.drain();
    r.advance(Duration::from_secs(300)).await;
    tokio::task::yield_now().await;
    assert!(r.drain().is_empty(), "no poll after a disconnect");
    assert!(!r.paths.data_dir.join("timetracking.json").exists());
}

#[tokio::test(start_paused = true)]
async fn shell_44_get_status_serves_a_fresh_cache_and_refreshes_a_stale_one() {
    let mut r = rig(true);
    r.next().await;
    let before = r.install.requests.load(Ordering::SeqCst);
    // Fresh: served as it is, no request and no publish.
    r.advance(Duration::from_millis(
        u64::try_from(CACHE_MAX_AGE_MS).unwrap() - 1,
    ))
    .await;
    let s = r.h.get_status().await;
    assert_eq!(s.as_of, T0);
    assert_eq!(r.install.requests.load(Ordering::SeqCst), before);
    assert!(r.drain().is_empty());
    // At 60 s it is stale: a refresh, and a publish.
    r.advance(Duration::from_millis(1)).await;
    let s = r.h.get_status().await;
    assert_eq!(s.as_of, r.clock.now_ms_());
    assert!(r.install.requests.load(Ordering::SeqCst) > before);
    assert!(!r.drain().is_empty());
}

#[tokio::test(start_paused = true)]
async fn shell_42_the_server_is_told_three_times_per_booking_and_twice_for_a_refused_one() {
    let mut r = rig(true);
    r.next().await;
    r.drain();
    let mut panel = ClockPanel::new();
    let mut reports = 0usize;
    let count = |intents: &[PanelIntent]| {
        intents
            .iter()
            .filter(|i| matches!(i, PanelIntent::Report(_)))
            .count()
    };

    // A successful booking: two pushes from `book` (before and after) and the panel's own.
    let res = r.h.book(Booking::Pause).await;
    assert!(res.is_ok());
    let pushed = r.drain().len();
    assert_eq!(pushed, 2);
    reports += pushed;
    reports += count(&panel.on_booked(Some(res)));
    assert_eq!(reports, 3);

    // A refused booking (start is not allowed while running): the pre-booking push and the panel's.
    let res = r.h.book(Booking::Start).await;
    assert_eq!(
        res.clone().unwrap_err(),
        "TimeTracking does not allow \"start\" right now."
    );
    let pushed = r.drain().len();
    assert_eq!(pushed, 1);
    let intents = panel.on_booked(Some(res));
    assert!(intents.iter().any(
        |i| matches!(i, PanelIntent::Alert(m) if m.starts_with("TimeTracking does not allow"))
    ));
    assert_eq!(pushed + count(&intents), 2);
}

#[tokio::test(start_paused = true)]
async fn shell_38_an_expired_session_refreshes_before_it_logs_in_again() {
    let mut r = rig(true);
    r.next().await;
    r.drain();
    r.install.log.lock().unwrap().clear();
    // Within the token's life (300 s, renewed 30 s early): no auth request, only the two reads.
    r.advance(POLL_INTERVAL).await;
    r.next().await;
    let paths: Vec<String> = r
        .install
        .log
        .lock()
        .unwrap()
        .iter()
        .map(|(p, _)| p.clone())
        .collect();
    assert_eq!(paths.len(), 2, "{paths:?}");
    assert!(!paths.iter().any(|p| p == "/api/auth/authorize"));
    // Past 270 s the token is expired: the refresh grant first (NOT the password), then the reads.
    r.install.log.lock().unwrap().clear();
    for _ in 0..4 {
        r.advance(POLL_INTERVAL).await;
        r.next().await;
    }
    let log = r.install.log.lock().unwrap().clone();
    let auth: Vec<&String> = log
        .iter()
        .filter(|(p, _)| p == "/api/auth/authorize")
        .filter_map(|(_, b)| b.as_ref())
        .collect();
    assert_eq!(auth.len(), 1, "one renewal in four minutes: {auth:?}");
    assert_eq!(
        auth[0],
        r#"{"grant_type":"refresh_token","refresh_token":"RT"}"#
    );
}

trait NowMs {
    fn now_ms_(&self) -> i64;
}
impl NowMs for ManualClock {
    fn now_ms_(&self) -> i64 {
        use pa_shell::timetracking::Clock;
        self.now_ms()
    }
}
