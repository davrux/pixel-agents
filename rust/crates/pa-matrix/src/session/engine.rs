//! The session engine: identity, boot (§4.1), the sync loop (§4.2), teardown, sign-out and wipe
//! (§4.5). Crypto operations are `impl Engine` in [`crate::session::crypto`], the live-event driver of the
//! notification pipeline in [`crate::session::live`].
//!
//! Concurrency: the lifecycle (login, boot, logout, teardown, identity change) is serialised by one
//! async mutex, [`Engine::life`]. What a view reads synchronously (client, crypto state, status)
//! is a snapshot in [`View`] behind a std lock, so `SessionHandle::client()` never waits on a
//! network call. Tasks (sync loop, crypto refresh, notification flush) stop through one watch
//! channel and are joined or aborted by [`Engine::teardown_running`].
//!
//! Ported from `native/crates/pa-matrix-session/src/engine.rs`. Changes: tasks go through
//! [`crate::rt`] (tokio on native, the page's executor in a browser), the small records through
//! [`crate::platform::KvStore`], and the persistent store is sqlite on native
//! or IndexedDB in a browser.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use matrix_sdk::authentication::matrix::MatrixSession;
use matrix_sdk::config::{RequestConfig, SyncSettings};
use matrix_sdk::ruma::api::client::filter::{FilterDefinition, LazyLoadOptions};
use matrix_sdk::ruma::api::client::sync::sync_events::v3::Filter;
use matrix_sdk::{Client, SessionMeta, SessionTokens, ThreadingSupport};
use tokio::sync::{Notify, mpsc, watch};

use crate::rt::JoinHandle;

/// The store configuration: the SDK's low-memory profile with the pool capped at four.
///
/// `sqlite_store` builds `SqliteStoreConfig::new`, i.e. a pool of physical cores x 4 connections
/// (32 on the dev machine), a 2 MB page cache per connection and a 10 MB journal limit, for each of
/// the four stores (state, crypto, event cache, media). The low-memory profile is 500 KB and 2 MB.
/// This client has one sync loop, one open room and media fetches, so four connections still overlap
/// and every extra one is a cache that fills up. Only runtime pragmas and the pool size differ: the
/// files, the directory and the passphrase are the same, so an existing store opens unchanged
/// (`tests/store_config.rs`).
#[cfg(not(target_family = "wasm"))]
pub fn low_memory_store_config(dir: &std::path::Path, pass: &str) -> matrix_sdk::SqliteStoreConfig {
    matrix_sdk::SqliteStoreConfig::with_low_memory_config(dir)
        .passphrase(Some(pass))
        .pool_max_size(4)
}

use crate::session::error::{ApiError, MatrixError};
use crate::session::homeserver;
use crate::session::lock::{LockError, StoreLock};
use crate::session::notify::Notifier as PipelineNotifier;
use crate::session::storage::StoreLocation;
use crate::session::storage::{LocalState, StoredSession};
use crate::session::texts;
use crate::session::types::*;

/// The long poll (MATRIX-21).
pub const SYNC_TIMEOUT: Duration = Duration::from_secs(30);
/// The first sync's timeline limit (MATRIX-21).
pub const INITIAL_SYNC_LIMIT: u32 = 20;
/// The wait for `POST /logout` at sign-out (MATRIX-16).
pub const LOGOUT_CAP: Duration = Duration::from_secs(5);
/// A response that comes back sooner than this after its request is followed by a pause: a
/// homeserver that does not long-poll (or a proxy that answers early) must not turn the loop into
/// a busy loop. Real long polls take seconds, so this never shows.
pub const MIN_SYNC_SPACING: Duration = Duration::from_millis(100);
/// The sync retry delays; the last repeats.
pub const BACKOFF: [Duration; 6] = [
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(16),
    Duration::from_secs(30),
    Duration::from_secs(60),
];

/// Where the crypto keys live this run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CryptoStorage {
    /// Encrypted sqlite store under the namespace directory (IndexedDB in a browser).
    Persistent,
    /// Memory only.
    Memory,
}

/// The names the notification pipeline uses; replaceable so pa-matrix-model's ports of
/// matrix-js-sdk's room and member names (§3.8) can take over.
pub trait Names: Send + Sync {
    /// The room's display name.
    fn room_name<'a>(&'a self, room: &'a matrix_sdk::Room) -> crate::rt::BoxFuture<'a, String>;
    /// A member's display name, or the mxid.
    fn member_name<'a>(
        &'a self,
        room: &'a matrix_sdk::Room,
        user: &'a matrix_sdk::ruma::UserId,
    ) -> crate::rt::BoxFuture<'a, String>;
    /// MATRIX-37: whether the room counts as a direct chat.
    fn is_dm<'a>(&'a self, room: &'a matrix_sdk::Room) -> crate::rt::BoxFuture<'a, bool>;
}

/// The SDK's own names. Good enough to say who and where; the model crate's ports are exact.
pub struct SdkNames;

impl Names for SdkNames {
    fn room_name<'a>(&'a self, room: &'a matrix_sdk::Room) -> crate::rt::BoxFuture<'a, String> {
        Box::pin(async move {
            room.display_name()
                .await
                .map(|n| n.to_string())
                .unwrap_or_else(|_| room.room_id().to_string())
        })
    }
    fn member_name<'a>(
        &'a self,
        room: &'a matrix_sdk::Room,
        user: &'a matrix_sdk::ruma::UserId,
    ) -> crate::rt::BoxFuture<'a, String> {
        Box::pin(async move {
            match room.get_member(user).await {
                Ok(Some(m)) => m.name().to_owned(),
                _ => user.to_string(),
            }
        })
    }
    fn is_dm<'a>(&'a self, room: &'a matrix_sdk::Room) -> crate::rt::BoxFuture<'a, bool> {
        Box::pin(async move {
            room.is_direct().await.unwrap_or(false) || room.joined_members_count() + room.invited_members_count() <= 2
        })
    }
}

/// The boundary type the model crates receive.
#[derive(Clone)]
pub struct MatrixClient {
    pub(crate) sdk: Client,
    pub(crate) pa_user_id: String,
    pub(crate) hs_base_url: String,
    pub(crate) names: Arc<dyn Names>,
}

impl MatrixClient {
    /// Wraps an SDK client that did not come from a session (the model crate's tests and tooling):
    /// the SDK's own names until [`crate::session::SessionHandle::set_names`] or the caller replaces them.
    pub fn from_parts(sdk: Client, pa_user_id: &str, hs_base_url: &str, names: Arc<dyn Names>) -> MatrixClient {
        MatrixClient {
            sdk,
            pa_user_id: pa_user_id.to_owned(),
            hs_base_url: hs_base_url.to_owned(),
            names,
        }
    }

    /// The SDK client.
    pub fn sdk(&self) -> &Client {
        &self.sdk
    }
    /// Own mxid.
    pub fn user_id(&self) -> String {
        self.sdk.user_id().map(ToString::to_string).unwrap_or_default()
    }
    /// This device.
    pub fn device_id(&self) -> String {
        self.sdk.device_id().map(ToString::to_string).unwrap_or_default()
    }
    /// The pixel-agents user this session belongs to.
    pub fn pa_user_id(&self) -> &str {
        &self.pa_user_id
    }
    /// The homeserver base URL.
    pub fn homeserver_base_url(&self) -> &str {
        &self.hs_base_url
    }
    /// `host[:port]` of the homeserver (what panel errors name, MATRIX-13).
    pub fn host(&self) -> String {
        crate::session::error::host_of_base_url(&self.hs_base_url)
    }
    /// The room, member and DM naming.
    pub fn names(&self) -> Arc<dyn Names> {
        self.names.clone()
    }
}

impl std::fmt::Debug for MatrixClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MatrixClient")
            .field("user_id", &self.user_id())
            .finish_non_exhaustive()
    }
}

/// What a view reads synchronously.
#[derive(Default)]
pub(crate) struct View {
    pub client: Option<MatrixClient>,
    pub crypto: CryptoState,
    pub storage: Option<CryptoStorage>,
    pub status: Option<ConnStatus>,
    pub warning: Option<String>,
    pub features: ServerFeatures,
    pub token_dead: bool,
    pub wipe_failed: bool,
    pub phase: Option<String>,
}

/// A running session.
pub(crate) struct Running {
    pub client: Client,
    pub ns: String,
    pub session: StoredSession,
    pub lock: Option<StoreLock>,
    pub stop: watch::Sender<bool>,
    pub tasks: Vec<JoinHandle<()>>,
}

/// Lifecycle state, behind [`Engine::life`].
#[derive(Default)]
pub(crate) struct Life {
    pub running: Option<Running>,
    /// The device id a soft logout keeps for the next login (MATRIX-14).
    pub relogin_device_id: Option<String>,
}

/// The notification side of the engine.
pub(crate) struct NotifState {
    pub pipeline: PipelineNotifier,
    pub prefs: crate::session::storage::DevicePrefs,
    pub attention: crate::session::notify::Attention,
    pub ever_prepared: bool,
    pub parked: crate::session::notify::ParkedSet,
    pub parked_events: Vec<crate::session::live::ParkedEvent>,
    pub timer_armed: bool,
}

/// An outstanding secret request (MATRIX-25).
pub(crate) struct Broker {
    pub tx: tokio::sync::oneshot::Sender<bool>,
    pub timer: JoinHandle<()>,
}

pub(crate) struct Engine {
    pub spawner: crate::rt::Spawner,
    pub local: LocalState,
    pub first_party: reqwest::Client,
    pub sdk_http: reqwest::Client,
    pub services: SessionServices,
    pub tx: mpsc::UnboundedSender<SessionSignal>,
    pub pa_user_id: Mutex<String>,
    pub life: tokio::sync::Mutex<Life>,
    pub view: RwLock<View>,
    pub notif: Mutex<NotifState>,
    pub retry: Notify,
    pub online: AtomicBool,
    pub broker: Mutex<Option<Broker>>,
    pub deferred_dm: Mutex<Option<String>>,
    pub login_busy: AtomicBool,
    pub names: RwLock<Arc<dyn Names>>,
    /// Test hook: how long a sync retry waits instead of [`BACKOFF`].
    pub backoff_override: Mutex<Option<Duration>>,
}

/// Waits until the stop signal is raised. A helper rather than `wait_for` inline, so the watch
/// guard it returns is dropped before anything else is awaited (it is not `Send`).
pub(crate) async fn stopped(rx: &mut watch::Receiver<bool>) {
    let _ = rx.wait_for(|s| *s).await;
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn read<T>(l: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    l.read().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn write<T>(l: &RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    l.write().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Engine {
    pub(crate) fn emit(&self, s: SessionSignal) {
        let _ = self.tx.send(s);
    }

    pub(crate) fn pa(&self) -> String {
        lock(&self.pa_user_id).clone()
    }

    pub(crate) fn view_read(&self) -> std::sync::RwLockReadGuard<'_, View> {
        read(&self.view)
    }

    pub(crate) fn view_write(&self) -> std::sync::RwLockWriteGuard<'_, View> {
        write(&self.view)
    }

    pub(crate) fn names(&self) -> Arc<dyn Names> {
        read(&self.names).clone()
    }

    /// Changes the strip's state and tells the app when it changed (§4.2).
    pub(crate) fn set_status(&self, status: ConnStatus) {
        {
            let mut v = self.view_write();
            if v.status == Some(status) {
                return;
            }
            v.status = Some(status);
        }
        self.emit(SessionSignal::Connection {
            status,
            online: matches!(status, ConnStatus::Connected | ConnStatus::Syncing),
            detail: None,
        });
    }

    pub(crate) fn set_crypto(&self, state: CryptoState) {
        {
            let mut v = self.view_write();
            if v.crypto == state {
                return;
            }
            v.crypto = state;
        }
        self.emit(SessionSignal::Crypto(state));
    }

    /// The boot phase the strip shows instead of the status label.
    fn set_phase(&self, phase: Option<String>) {
        self.view_write().phase = phase.clone();
        self.emit(SessionSignal::Phase(phase));
    }

    fn set_warning(&self, w: Option<String>) {
        self.view_write().warning = w.clone();
        self.emit(SessionSignal::Warning(w));
    }

    /// The device id a soft logout left for this pixel-agents user: in memory first, else on disk
    /// (DEV-MXS-04: the TypeScript keeps it in memory only, so a restart lost it and minted a new
    /// device on top of the old one's store).
    fn relogin_device(&self, life: &Life) -> Option<String> {
        life.relogin_device_id
            .clone()
            .or_else(|| self.local.soft_device(&self.pa()))
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    }

    fn remember_relogin_device(&self, life: &mut Life, id: Option<String>) {
        life.relogin_device_id = id.clone();
        self.local.set_soft_device(&self.pa(), id.as_deref());
    }

    // ------------------------------------------------------------------ discovery and login

    /// MATRIX-09 / MATRIX-10 for the login view: discovery, the hint, and the SSO refusal.
    pub(crate) async fn discover(&self, raw: &str) -> Result<Discovery, MatrixError> {
        let hs = homeserver::discover(&self.first_party, raw)
            .await
            .map_err(|e| MatrixError::Address(e.text().to_owned()))?;
        // The hint is shown only when the TYPED value normalises and its origin differs.
        let hint = match homeserver::normalise(raw) {
            Ok(typed) if typed.origin != hs.origin => Some(texts::signing_in_to(&hs.origin)),
            _ => None,
        };
        Ok(Discovery { homeserver: hs, hint })
    }

    pub(crate) async fn login(self: &Arc<Self>, req: LoginRequest) -> Result<(), MatrixError> {
        // A second submit while one is running is ignored.
        if self.login_busy.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        let result = self.login_inner(req).await;
        self.login_busy.store(false, Ordering::Release);
        result
    }

    async fn login_inner(self: &Arc<Self>, req: LoginRequest) -> Result<(), MatrixError> {
        let discovery = self.discover(&req.homeserver).await?;
        let hs = discovery.homeserver;
        if !homeserver::probe_login_flows(&self.first_party, &hs.base_url).await? {
            return Err(MatrixError::SsoOnly);
        }
        let mut life = self.life.lock().await;
        let device = self.relogin_device(&life);
        let answer = homeserver::login_with_password(
            &self.first_party,
            &hs.base_url,
            &req.user,
            &req.password,
            device.as_deref(),
        )
        .await?;
        // Success consumes the carried device id; a failure above keeps it (MATRIX-14).
        self.remember_relogin_device(&mut life, None);
        let session = StoredSession {
            hs_base_url: hs.base_url.clone(),
            hs_origin: hs.origin.clone(),
            user_id: answer.user_id,
            device_id: answer.device_id,
            access_token: answer.access_token,
            saved_at: crate::rt::now_ms(),
        };
        // A running client of another session goes first.
        self.teardown_locked(&mut life).await;
        let pa = self.pa();
        let persisted = self.local.save_session(&pa, &session);
        if !persisted {
            tracing::warn!("matrix: no secret store; this session will not survive a restart");
        }
        self.boot(&mut life, session).await
    }

    // ------------------------------------------------------------------------------- boot

    /// Starts the stored session of the current identity, if there is one (MATRIX-03).
    pub(crate) async fn start_stored(self: &Arc<Self>) {
        let pa = self.pa();
        let Some(session) = self.local.load_session(&pa) else {
            self.emit(SessionSignal::SignedOut);
            return;
        };
        let mut life = self.life.lock().await;
        if life.running.is_some() {
            return;
        }
        let _ = self.boot(&mut life, session).await;
    }

    /// §4.1. Emits its own signals; the returned error is what the login call reports.
    pub(crate) async fn boot(self: &Arc<Self>, life: &mut Life, session: StoredSession) -> Result<(), MatrixError> {
        let pa = self.pa();
        let ns = self.local.namespace(&pa, &session.hs_origin, &session.user_id);
        self.set_phase(Some(texts::STARTING_ENCRYPTION.to_owned()));

        // 1. Single writer. A lock that cannot be opened at all degrades to a warning (the
        // primitive is missing), a held lock refuses the boot.
        let mut warning: Option<String> = None;
        let lock = match self.acquire_lock(&ns) {
            Ok(l) => Some(l),
            Err(LockError::Held) => {
                self.set_phase(None);
                self.set_status(ConnStatus::Offline);
                self.emit(SessionSignal::Refused(BootRefusal::LockedOut));
                return Err(MatrixError::LockedOut);
            }
            Err(LockError::Io(e)) => {
                tracing::warn!("matrix: store lock unavailable: {e}");
                warning =
                    Some("Can't detect other windows of this app — keep Matrix open in only one window.".to_owned());
                None
            }
        };

        // 2. A wipe an earlier session could not finish is retried; a namespace that still has
        // one pending is not reused (its key is already gone).
        let still = self.local.drain_pending_wipes().await;
        if still.contains(&self.local.pending_name(&ns)) {
            drop(lock);
            self.set_phase(None);
            self.emit(SessionSignal::Refused(BootRefusal::WipePending));
            return Err(MatrixError::WipePending);
        }

        // 3. A store left by another device of this account on this namespace belongs to a device
        // that no longer exists on the server; it cannot be opened with this login (DEV-MXS-04).
        if let Some(prev) = self.local.store_device(&ns)
            && prev != session.device_id
        {
            tracing::info!("matrix: the namespace holds another device's store; starting it afresh");
            self.local.discard_store(&ns).await;
        }
        let location = self.local.store_location(&ns);

        // 4. Client and crypto store: persistent first, memory the only fallback.
        let key = self.local.load_or_create_store_key(&ns);
        let mut built: Option<(Client, CryptoStorage)> = None;
        if let Some(key) = key {
            let passphrase = base64_key(&key);
            match self.build_client(&session, Some((&location, &passphrase))).await {
                Ok(c) => built = Some((c, CryptoStorage::Persistent)),
                Err(e) => tracing::warn!("matrix: persistent store unavailable: {e}"),
            }
        }
        let (client, storage) = match built {
            Some(b) => b,
            None => match self.build_client(&session, None).await {
                Ok(c) => {
                    let w = texts::MEMORY_ONLY_WARNING;
                    warning = Some(match warning.take() {
                        Some(prev) => format!("{prev} {w}"),
                        None => w.to_owned(),
                    });
                    (c, CryptoStorage::Memory)
                }
                Err(e) => {
                    drop(lock);
                    let reason = e.to_string();
                    self.set_phase(None);
                    self.emit(SessionSignal::Refused(BootRefusal::Failed(reason.clone())));
                    return Err(MatrixError::EncryptionUnavailable(reason));
                }
            },
        };
        if storage == CryptoStorage::Persistent {
            self.local.set_store_device(&ns, &session.device_id);
        }

        // 5. Wire the listeners after the client exists and before the first sync; the sync task
        // is what starts the traffic.
        let (stop_tx, stop_rx) = watch::channel(false);
        let mc = MatrixClient {
            sdk: client.clone(),
            pa_user_id: pa.clone(),
            hs_base_url: session.hs_base_url.clone(),
            names: self.names(),
        };
        {
            let mut v = self.view_write();
            v.client = Some(mc);
            v.storage = Some(storage);
            v.token_dead = false;
            v.wipe_failed = false;
            v.status = None;
            v.crypto = if storage == CryptoStorage::Memory {
                CryptoState::MemoryOnly
            } else {
                CryptoState::Unknown
            };
        }
        {
            let mut n = lock_notif(self);
            n.ever_prepared = false;
            n.pipeline.destroy();
            n.parked.clear();
            n.parked_events.clear();
            n.prefs = self.local.read_prefs();
        }
        self.set_warning(warning);
        self.set_phase(None);
        self.emit(SessionSignal::Ready {
            user_id: session.user_id.clone(),
            device_id: session.device_id.clone(),
        });
        self.set_status(ConnStatus::Connecting);
        let initial_crypto = read(&self.view).crypto;
        self.emit(SessionSignal::Crypto(initial_crypto));

        let mut tasks = Vec::new();
        crate::session::live::wire(self, &client);
        tasks.push(
            self.spawner
                .spawn(sync_task(self.clone(), client.clone(), stop_rx.clone())),
        );
        tasks.push(self.spawner.spawn(crate::session::crypto::crypto_task(
            self.clone(),
            client.clone(),
            stop_rx.clone(),
        )));
        tasks.push(
            self.spawner
                .spawn(crate::session::live::keys_task(self.clone(), client.clone(), stop_rx)),
        );

        life.running = Some(Running {
            client,
            ns,
            session,
            lock,
            stop: stop_tx,
            tasks,
        });
        Ok(())
    }

    async fn build_client(
        &self,
        session: &StoredSession,
        store: Option<(&StoreLocation, &str)>,
    ) -> Result<Client, String> {
        let mut b = Client::builder()
            .homeserver_url(&session.hs_base_url)
            .http_client(self.sdk_http.clone())
            // The SDK retries a transient failure (a 5xx, a 429) for up to 15 minutes by default,
            // inside the request. For the sync loop that would keep the strip on `Connected`
            // through an outage and make `Retry now` a no-op, so a failure is reported at once and
            // the loop's own back-off decides when to try again (MATRIX-22, DEV-MXS-07).
            .request_config(RequestConfig::new().disable_retry())
            .with_threading_support(ThreadingSupport::Enabled {
                with_subscriptions: false,
            })
            .with_encryption_settings(matrix_sdk::encryption::EncryptionSettings {
                auto_enable_cross_signing: false,
                backup_download_strategy: matrix_sdk::encryption::BackupDownloadStrategy::AfterDecryptionFailure,
                auto_enable_backups: false,
            });
        if let Some((location, pass)) = store {
            b = with_store(b, location, pass)?;
        }
        let client = b.build().await.map_err(|e| e.to_string())?;
        let user_id: matrix_sdk::ruma::OwnedUserId = session
            .user_id
            .parse()
            .map_err(|_| "the stored user id is not valid".to_owned())?;
        let device_id: matrix_sdk::ruma::OwnedDeviceId = session.device_id.as_str().into();
        client
            .restore_session(MatrixSession {
                meta: SessionMeta { user_id, device_id },
                tokens: SessionTokens {
                    access_token: session.access_token.clone(),
                    refresh_token: None,
                },
            })
            .await
            .map_err(|e| e.to_string())?;
        Ok(client)
    }

    // -------------------------------------------------------------------------- teardown

    /// MATRIX-07: stops sync and tasks, releases the lock, drops the client. Never deletes
    /// storage.
    pub(crate) async fn teardown_locked(&self, life: &mut Life) {
        if let Some(run) = life.running.take() {
            self.teardown_running(run).await;
        }
    }

    pub(crate) async fn teardown_running(&self, mut run: Running) {
        let _ = run.stop.send(true);
        for t in run.tasks.drain(..) {
            t.abort();
            let _ = t.await;
        }
        self.settle_broker(false);
        {
            let mut n = lock_notif(self);
            n.pipeline.destroy();
            n.parked.clear();
            n.parked_events.clear();
            n.ever_prepared = false;
        }
        {
            let mut v = self.view_write();
            v.client = None;
            v.storage = None;
            v.crypto = CryptoState::Unavailable;
            v.warning = None;
            v.phase = None;
        }
        if let Some(mut l) = run.lock.take() {
            l.release();
        }
        drop(run.client);
    }

    // ------------------------------------------------------------------------- sign-out

    /// A request failed with `M_UNKNOWN_TOKEN`: soft (keys kept, device re-adopted at the next
    /// login) or hard (the store is wiped, no `/logout`).
    pub(crate) async fn remote_logout(self: &Arc<Self>, soft: bool) {
        let mut life = self.life.lock().await;
        let Some(run) = life.running.take() else {
            return;
        };
        self.view_write().token_dead = true;
        let pa = self.pa();
        let ns = run.ns.clone();
        let device = run.session.device_id.clone();
        self.teardown_running(run).await;
        self.local.clear_session(&pa);
        if soft {
            self.remember_relogin_device(&mut life, Some(device));
        } else {
            self.remember_relogin_device(&mut life, None);
            let w = self.local.wipe_namespace(&ns, &pa).await;
            if !w.ok {
                self.view_write().wipe_failed = true;
                self.emit(SessionSignal::WipeFailed);
            }
        }
        self.set_status(ConnStatus::SignedOut);
        self.emit(SessionSignal::LoggedOut { expired: true, soft });
    }

    /// MATRIX-16. `hard` is the manual sign-out: `/logout` unless the token is dead (waiting at
    /// most 5 s), then the wipe. Not hard: stop and forget the session, keep the keys.
    pub(crate) async fn logout(self: &Arc<Self>, hard: bool) -> Result<(), MatrixError> {
        let mut life = self.life.lock().await;
        let Some(run) = life.running.take() else {
            // Nothing running: signed out already, or a refused boot. Still clear what is stored.
            let pa = self.pa();
            if hard && let Some(s) = self.local.load_session(&pa) {
                let ns = self.local.namespace(&pa, &s.hs_origin, &s.user_id);
                let w = self.local.wipe_namespace(&ns, &pa).await;
                if !w.ok {
                    self.emit(SessionSignal::WipeFailed);
                }
            }
            self.local.clear_session(&pa);
            self.set_status(ConnStatus::SignedOut);
            self.emit(SessionSignal::LoggedOut {
                expired: false,
                soft: false,
            });
            return Ok(());
        };
        let pa = self.pa();
        let ns = run.ns.clone();
        let token_dead = self.view_read().token_dead;
        // Stop syncing first, so nothing races the logout.
        let _ = run.stop.send(true);
        if hard && !token_dead {
            let client = run.client.clone();
            let _ = crate::rt::timeout(LOGOUT_CAP, client.matrix_auth().logout()).await;
        }
        self.teardown_running(run).await;
        self.remember_relogin_device(&mut life, None);
        if hard {
            let w = self.local.wipe_namespace(&ns, &pa).await;
            if !w.ok {
                self.view_write().wipe_failed = true;
                self.emit(SessionSignal::WipeFailed);
            }
        } else {
            self.local.clear_session(&pa);
        }
        self.set_status(ConnStatus::SignedOut);
        self.emit(SessionSignal::LoggedOut {
            expired: false,
            soft: false,
        });
        Ok(())
    }

    /// MATRIX-19 "Start fresh": the next boot derives a new namespace.
    pub(crate) async fn start_fresh(self: &Arc<Self>) -> bool {
        let _life = self.life.lock().await;
        self.local.start_fresh(&self.pa())
    }

    /// MATRIX-02: the identity changed; the running client is destroyed and restarted under the
    /// right one.
    pub(crate) async fn set_identity(self: &Arc<Self>, pa: &str) {
        {
            let mut cur = lock(&self.pa_user_id);
            if *cur == pa {
                return;
            }
            *cur = pa.to_owned();
        }
        {
            let mut life = self.life.lock().await;
            self.teardown_locked(&mut life).await;
            life.relogin_device_id = None;
        }
        self.start_stored().await;
    }

    /// A full destroy (MATRIX-07): `pagehide` in the TypeScript, application exit here.
    pub(crate) async fn shutdown(self: &Arc<Self>) {
        let mut life = self.life.lock().await;
        self.teardown_locked(&mut life).await;
    }

    /// The OS network state (MATRIX-22): going offline shows `Offline`; going online retries now.
    pub(crate) fn set_online(&self, online: bool) {
        let was = self.online.swap(online, Ordering::AcqRel);
        if was == online {
            return;
        }
        if online {
            self.retry.notify_one();
        } else if self.view_read().client.is_some() {
            self.set_status(ConnStatus::Offline);
        }
    }

    pub(crate) fn backoff(&self, attempt: u32) -> Duration {
        if let Some(d) = *lock(&self.backoff_override) {
            return d;
        }
        BACKOFF[(attempt.saturating_sub(1) as usize).min(BACKOFF.len() - 1)]
    }
}

impl Engine {
    /// The single-writer lock of a namespace (MATRIX-18): a file lock on native.
    #[cfg(not(target_family = "wasm"))]
    fn acquire_lock(&self, ns: &str) -> Result<StoreLock, LockError> {
        StoreLock::acquire(&self.local.lock_path(ns))
    }

    /// In a browser the TypeScript asked for a Web Lock; this port relies on matrix-sdk's own
    /// cross-process lock of the IndexedDB crypto store instead (DEV, see crate docs).
    #[cfg(target_family = "wasm")]
    fn acquire_lock(&self, _ns: &str) -> Result<StoreLock, LockError> {
        Ok(StoreLock::browser())
    }
}

/// Puts the persistent store on a client builder.
#[cfg(not(target_family = "wasm"))]
fn with_store(
    b: matrix_sdk::ClientBuilder,
    location: &StoreLocation,
    pass: &str,
) -> Result<matrix_sdk::ClientBuilder, String> {
    let StoreLocation::Dir(dir) = location;
    crate::session::storage::create_private_dir(dir).map_err(|e| e.to_string())?;
    Ok(b.sqlite_store_with_config_and_cache_path(low_memory_store_config(dir, pass), None::<&std::path::Path>))
}

/// Puts the persistent store on a client builder.
#[cfg(target_family = "wasm")]
#[allow(clippy::unnecessary_wraps)]
fn with_store(
    b: matrix_sdk::ClientBuilder,
    location: &StoreLocation,
    pass: &str,
) -> Result<matrix_sdk::ClientBuilder, String> {
    let StoreLocation::IndexedDb(name) = location;
    Ok(b.indexeddb_store(name, Some(pass)))
}

pub(crate) fn lock_notif(e: &Engine) -> std::sync::MutexGuard<'_, NotifState> {
    lock(&e.notif)
}

fn base64_key(key: &[u8; 32]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(key)
}

/// The sync filter (client.ts:193-199): lazy-loaded members and, when the server supports it,
/// unread thread notifications; the first request adds the timeline limit.
fn filter_definition(limit: Option<u32>, thread_unread: bool) -> FilterDefinition {
    let mut def = FilterDefinition::default();
    def.room.state.lazy_load_options = LazyLoadOptions::Enabled {
        include_redundant_members: false,
    };
    def.room.timeline.limit = limit.map(Into::into);
    def.room.timeline.unread_thread_notifications = thread_unread;
    def
}

/// The sync loop (§4.2). Status before the first complete sync is `Syncing` whatever happens;
/// after it, success is `Connected` and a failure `Reconnecting`.
pub(crate) async fn sync_task(eng: Arc<Engine>, client: Client, mut stop: watch::Receiver<bool>) {
    // MATRIX-102: ask for the server's versions before the first /sync. A failure is not fatal:
    // sync starts and the three switches stay off for the run.
    match client.fetch_server_versions(None).await {
        Ok(v) => {
            let features =
                ServerFeatures::from_versions(&v.versions, &|k| v.unstable_features.get(k).copied().unwrap_or(false));
            eng.view_write().features = features;
        }
        Err(e) => tracing::warn!("matrix: /versions failed: {e}"),
    }
    let thread_unread = eng.view_read().features.threads;
    // The filter is created once (`POST /user/{me}/filter`); the first /sync carries the inline
    // definition with the timeline limit, later ones the id.
    let filter_id = client
        .get_or_upload_filter("pa-mx", filter_definition(None, thread_unread))
        .await
        .ok();
    eng.set_status(ConnStatus::Syncing);
    let mut prepared = false;
    let mut attempt: u32 = 0;
    loop {
        if *stop.borrow() {
            return;
        }
        if !eng.online.load(Ordering::Acquire) {
            eng.set_status(ConnStatus::Offline);
            tokio::select! {
                _ = crate::session::engine::stopped(&mut stop) => return,
                _ = eng.retry.notified() => {}
            }
            if !eng.online.load(Ordering::Acquire) {
                continue;
            }
        }
        let initial = !matches!(
            client
                .state_store()
                .get_kv_data(matrix_sdk::store::StateStoreDataKey::SyncToken)
                .await,
            Ok(Some(_))
        );
        let mut settings = SyncSettings::default().timeout(SYNC_TIMEOUT);
        if initial {
            settings = settings.filter(Filter::FilterDefinition(filter_definition(
                Some(INITIAL_SYNC_LIMIT),
                thread_unread,
            )));
        } else if let Some(id) = &filter_id {
            settings = settings.filter(Filter::FilterId(id.clone()));
        }
        let started = crate::rt::Instant::now();
        let result = tokio::select! {
            _ = crate::session::engine::stopped(&mut stop) => return,
            r = client.sync_once(settings) => r,
        };
        let spacing = MIN_SYNC_SPACING.saturating_sub(started.elapsed());
        match result {
            Ok(resp) => {
                attempt = 0;
                let was_prepared = prepared;
                if !prepared {
                    prepared = true;
                    lock_notif(&eng).ever_prepared = true;
                }
                eng.set_status(ConnStatus::Connected);
                crate::session::live::after_sync(&eng, &client, &resp, was_prepared).await;
                if !spacing.is_zero() {
                    tokio::select! {
                        _ = crate::session::engine::stopped(&mut stop) => return,
                        _ = crate::rt::sleep(spacing) => {}
                    }
                }
            }
            Err(e) => {
                let api = ApiError::from_sdk(&e);
                if api.is_unknown_token() {
                    let eng2 = eng.clone();
                    let soft = api.soft_logout;
                    eng.spawner.spawn(async move { eng2.remote_logout(soft).await });
                    return;
                }
                if prepared {
                    eng.set_status(ConnStatus::Reconnecting);
                }
                attempt += 1;
                // A rate limit names its own wait; the loop never retries sooner than that.
                let wait = eng
                    .backoff(attempt)
                    .max(api.retry_after_ms.map_or(Duration::ZERO, |ms| {
                        Duration::from_millis(ms).min(Duration::from_secs(300))
                    }));
                tracing::info!("matrix: sync failed ({api}); retrying in {wait:?}");
                tokio::select! {
                    _ = crate::session::engine::stopped(&mut stop) => return,
                    _ = eng.retry.notified() => {}
                    _ = crate::rt::sleep(wait) => {}
                }
            }
        }
    }
}

/// `Retry now`.
pub(crate) fn retry_now(eng: &Engine) {
    eng.retry.notify_one();
}
