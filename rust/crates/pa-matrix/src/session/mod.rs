//! The matrix-sdk 0.20 client lifecycle and E2EE (wave 4): identity resolution, auto-start,
//! homeserver discovery, password login (SSO-only refused), persistence per pixel-agents user with
//! secrets in the SecretStore, soft and hard logout, the single-writer store lock
//! (`std::fs::File::try_lock`), classic `/sync` v2, crypto state, recovery, key backup, key
//! export/import, verification toasts (never accepted), UTD handling, the encryption dialogs and
//! the notification pipeline.
//!
//! Nothing Matrix starts before an identity and a stored session exist (MATRIX-03). The first
//! native login is a new device (DEV-14).
//!
//! The pure parts (address normalisation, error wording and routing, namespaces, the key file
//! structure, the notification state machine, the UTD table) are ports pinned against fixtures
//! recorded from the TypeScript original; the stateful parts are tested against matrix-sdk's
//! `MatrixMockServer`. `native/docs/OPEN.md` lists every deviation (DEV-MXS-nn).
//!
//! Ported from `native/crates/pa-matrix-session/src/lib.rs`. The egui views (`views/`) and their
//! `Intent` enum are gone: a host drives [`SessionHandle`] directly or through
//! [`crate::MatrixService`].

pub mod crypto;
pub mod engine;
pub mod error;
pub mod format;
pub mod homeserver;
pub mod keyfile;
mod live;
pub mod lock;
pub mod notify;
pub mod recovery_key;
pub mod room_encryption;
pub mod storage;
pub mod texts;
mod types;
pub mod utd;

pub use matrix_sdk as sdk;

pub use crypto::{ImportOutcome, PasswordPrompt, UNLOCK_WAIT};
pub use engine::{CryptoStorage, MatrixClient, Names, SdkNames};
pub use error::{ApiError, ErrorOrigin, MatrixError, Sink, Surface};
pub use types::*;

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, RwLock};

use engine::{Engine, Life, NotifState, View};

/// Event stream.
pub type EventRx<T> = tokio::sync::mpsc::UnboundedReceiver<T>;

/// The session service.
pub struct MatrixSession;

impl MatrixSession {
    /// Starts (or stays idle until login) for pixel-agents user `pa_user_id`: with a stored
    /// session the client boots in the background, so sync, unread and notifications run with the
    /// panel closed (MATRIX-03); without one the first signal is `SignedOut`.
    ///
    /// Must be called inside a tokio runtime. The OS services come as [`SessionServices`] because
    /// the session's tasks outlive the call (the scaffold's `&Platform` cannot be borrowed by a
    /// task).
    pub fn start(
        pa_user_id: &str,
        paths: StorePaths,
        http: &HttpClients,
        services: SessionServices,
    ) -> (SessionHandle, EventRx<SessionSignal>) {
        Self::start_on(crate::rt::Spawner::current(), pa_user_id, paths, http, services)
    }

    /// [`start`](Self::start) on an explicit runtime.
    pub fn start_on(
        spawner: crate::rt::Spawner,
        pa_user_id: &str,
        paths: StorePaths,
        http: &HttpClients,
        services: SessionServices,
    ) -> (SessionHandle, EventRx<SessionSignal>) {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let first_party = http.first_party.clone();
        let sdk_http = http.sdk.clone();
        let local = storage::LocalState::from_paths(&paths, services.secrets.clone());
        let prefs = local.read_prefs();
        let engine = Arc::new(Engine {
            spawner: spawner.clone(),
            local,
            first_party,
            sdk_http,
            services,
            tx,
            pa_user_id: Mutex::new(pa_user_id.to_owned()),
            life: tokio::sync::Mutex::new(Life::default()),
            view: RwLock::new(View::default()),
            notif: Mutex::new(NotifState {
                pipeline: notify::Notifier::new(),
                prefs,
                attention: notify::Attention::default(),
                ever_prepared: false,
                parked: notify::ParkedSet::default(),
                parked_events: Vec::new(),
                timer_armed: false,
            }),
            retry: tokio::sync::Notify::new(),
            online: AtomicBool::new(true),
            broker: Mutex::new(None),
            deferred_dm: Mutex::new(None),
            login_busy: AtomicBool::new(false),
            names: RwLock::new(Arc::new(SdkNames)),
            backoff_override: Mutex::new(None),
        });
        let e = engine.clone();
        spawner.spawn(async move { e.start_stored().await });
        (SessionHandle { engine }, rx)
    }

    /// MATRIX-02: before the server has told us who we are, the one stored session on this
    /// device, if there is exactly one. Two or more and no server leave Matrix disabled.
    pub fn stored_identity(paths: &StorePaths, secrets: Arc<dyn crate::platform::SecretStore>) -> Option<String> {
        let local = storage::LocalState::from_paths(paths, secrets);
        match local.stored_session_ids().as_slice() {
            [one] => Some(if one == "_" { String::new() } else { one.clone() }),
            _ => None,
        }
    }
}

/// The two HTTP clients of a session: first-party requests (discovery, login flows, password
/// login: redirects refused) and the client handed to matrix-sdk. The native client built both
/// from its TOFU trust store (`pa-net`); here the host passes them, or takes the defaults.
#[derive(Clone, Debug)]
pub struct HttpClients {
    /// Discovery and login.
    pub first_party: reqwest::Client,
    /// matrix-sdk's requests.
    pub sdk: reqwest::Client,
}

impl Default for HttpClients {
    /// The platform's certificate verification, the timeouts of the native client.
    fn default() -> Self {
        HttpClients {
            first_party: homeserver::default_first_party_client().unwrap_or_default(),
            sdk: homeserver::default_sdk_client().unwrap_or_default(),
        }
    }
}

impl HttpClients {
    /// Both clients from one rustls configuration (a TOFU trust store, a pinned CA).
    #[cfg(not(target_family = "wasm"))]
    pub fn from_tls(tls: &Arc<rustls::ClientConfig>) -> HttpClients {
        HttpClients {
            first_party: homeserver::first_party_client(tls).unwrap_or_default(),
            sdk: reqwest::Client::builder()
                .tls_backend_preconfigured((**tls).clone())
                .connect_timeout(homeserver::CONNECT_TIMEOUT)
                .read_timeout(homeserver::READ_TIMEOUT)
                .build()
                .unwrap_or_default(),
        }
    }
}

/// Control handle. Cheap to clone.
#[derive(Clone)]
pub struct SessionHandle {
    engine: Arc<Engine>,
}

impl SessionHandle {
    /// MATRIX-09 / MATRIX-10 for the login view: discovery of the typed address and the hint
    /// `Signing in to <origin>` when it differs.
    pub async fn discover(&self, typed: &str) -> Result<Discovery, MatrixError> {
        self.engine.discover(typed).await
    }

    /// Password login (MATRIX-11): discovery, the flow probe (SSO-only is refused), the login, the
    /// session saved, the store started. A second call while one is running is ignored.
    pub async fn login(&self, req: LoginRequest) -> Result<(), MatrixError> {
        self.engine.login(req).await
    }

    /// Sign out. `hard` is the manual sign-out of MATRIX-16 (`/logout`, then the wipe); otherwise
    /// the session is dropped and the keys are kept.
    pub async fn logout(&self, hard: bool) -> Result<(), MatrixError> {
        self.engine.logout(hard).await
    }

    /// The client, once ready.
    pub fn client(&self) -> Option<MatrixClient> {
        self.engine.view_read().client.clone()
    }

    /// Current crypto state.
    pub fn crypto(&self) -> CryptoState {
        self.engine.view_read().crypto
    }

    /// The strip's state, once a session exists.
    pub fn status(&self) -> Option<ConnStatus> {
        self.engine.view_read().status
    }

    /// The warning under the strip, if any.
    pub fn warning(&self) -> Option<String> {
        self.engine.view_read().warning.clone()
    }

    /// Whether a wipe left data behind (the banner stays for the rest of the run).
    pub fn wipe_failed(&self) -> bool {
        self.engine.view_read().wipe_failed
    }

    /// What the server's `/versions` said about threads (MATRIX-102).
    pub fn server_features(&self) -> ServerFeatures {
        self.engine.view_read().features
    }

    /// The pixel-agents identity the session runs under.
    pub fn identity(&self) -> String {
        self.engine.pa()
    }

    /// MATRIX-02: the identity arrived or changed; the running client is destroyed and restarted
    /// under the right one.
    pub async fn set_identity(&self, pa_user_id: &str) {
        self.engine.set_identity(pa_user_id).await;
    }

    /// Unlock with a recovery key or phrase (MATRIX-24).
    pub async fn unlock(&self, key_or_phrase: &str) -> Result<UnlockOutcome, MatrixError> {
        Ok(self.engine.unlock(key_or_phrase).await)
    }

    /// `Cancel`: a pending secret request resolves "no key" and the state stays as it was.
    pub fn cancel_unlock(&self) {
        self.engine.settle_broker(false);
    }

    /// MATRIX-26.
    pub async fn set_up_recovery(&self, ask_password: PasswordPrompt) -> Result<SetUpOutcome, MatrixError> {
        self.engine.set_up_recovery(ask_password).await
    }

    /// Re-derives the crypto state (the `Retry` of `Couldn't check your recovery status.`).
    pub async fn refresh_crypto(&self) {
        self.engine.refresh_crypto().await;
    }

    /// MATRIX-27: the backup chip.
    pub async fn backup_status(&self) -> BackupStatus {
        self.engine.backup_status().await
    }

    /// MATRIX-27: `Connect backup`.
    pub async fn connect_backup(&self) -> Result<(), MatrixError> {
        self.engine.connect_backup().await
    }

    /// MATRIX-27: `Restore from backup`; returns `(imported, total)`.
    pub async fn restore_backup(
        &self,
        progress: &(dyn Fn(Option<u32>) + Send + Sync),
    ) -> Result<(u32, u32), MatrixError> {
        self.engine.restore_backup(progress).await
    }

    /// MATRIX-30: the read-only device panel.
    pub async fn devices(&self) -> Option<Devices> {
        self.engine.devices().await
    }

    /// MATRIX-28: export room keys in the Megolm key-file format.
    pub async fn export_keys(&self, passphrase: &str) -> Result<Vec<u8>, MatrixError> {
        self.engine.export_keys(passphrase).await
    }

    /// MATRIX-29: import a key file.
    pub async fn import_keys(&self, file: &[u8], passphrase: &str) -> Result<ImportOutcome, MatrixError> {
        self.engine.import_keys(file, passphrase).await
    }

    /// `Retry now` (MATRIX-22).
    pub fn retry_now(&self) {
        engine::retry_now(&self.engine);
    }

    /// The OS network state: offline shows `Offline`, online retries at once.
    pub fn set_online(&self, online: bool) {
        self.engine.set_online(online);
    }

    /// MATRIX-19 "Start fresh": the next boot derives a new namespace.
    pub async fn start_fresh(&self) -> bool {
        self.engine.start_fresh().await
    }

    /// MATRIX-17: `openDm` while signed out remembers the target; after the next successful login
    /// the panel asks [`take_deferred_dm`](Self::take_deferred_dm) and opens it.
    pub fn defer_dm(&self, mxid: &str) {
        *engine::lock(&self.engine.deferred_dm) = Some(mxid.to_owned());
    }

    /// The deferred DM target, once.
    pub fn take_deferred_dm(&self) -> Option<String> {
        engine::lock(&self.engine.deferred_dm).take()
    }

    /// MATRIX-93: the device-scoped preferences.
    pub fn prefs(&self) -> storage::DevicePrefs {
        engine::lock_notif(&self.engine).prefs
    }

    /// MATRIX-93: sets and persists the preferences; they survive sign-out.
    pub fn set_prefs(&self, prefs: storage::DevicePrefs) {
        self.engine.local.write_prefs(prefs);
        engine::lock_notif(&self.engine).prefs = prefs;
    }

    /// What the reader is attending to (MATRIX-90): the panel open, the app focused, the room on
    /// screen. Read at each notification.
    pub fn set_attention(&self, attention: notify::Attention) {
        engine::lock_notif(&self.engine).attention = attention;
    }

    /// Replaces the naming used by notifications (the model crate's ports of the JS algorithms).
    pub fn set_names(&self, names: Arc<dyn Names>) {
        *self
            .engine
            .names
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = names;
    }

    /// Whether the panel window was open last time (`pa-mx-win-open`), part of the auto-start
    /// decision the host makes.
    pub fn window_was_open(&self) -> bool {
        self.engine.local.window_was_open()
    }

    /// Records the window state.
    pub fn set_window_open(&self, open: bool) {
        self.engine.local.set_window_open(open);
    }

    /// MATRIX-07: destroys the running client: sync stopped, the lock released, nothing deleted.
    pub async fn shutdown(&self) {
        self.engine.shutdown().await;
    }

    /// Test and tooling hook: how long a failed sync waits before retrying.
    #[doc(hidden)]
    pub fn set_backoff_for_tests(&self, d: Option<std::time::Duration>) {
        *engine::lock(&self.engine.backoff_override) = d;
    }
}
