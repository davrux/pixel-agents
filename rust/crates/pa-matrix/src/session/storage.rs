//! Namespaces, persistence and the sign-out wipe (MATRIX-12, MATRIX-16, MATRIX-19, §4.5, §5).
//!
//! The logical records are the TypeScript's (`storage.ts`, `session.ts`): a session record per
//! pixel-agents user, a 32-byte crypto store key per namespace, a namespace generation bumped by
//! "Start fresh", a list of wipes that did not finish, and the device-scoped preferences. Their
//! physical homes differ, because localStorage and IndexedDB do not exist here:
//!
//! - **secrets live in the OS secret store and nowhere else**: the access token and the store key.
//!   There is no plaintext fallback (pa-platform's rule). Without a secret store a session cannot
//!   persist, and the crypto store falls back to memory with the MATRIX-20 warning;
//! - the non-secret part of the session record, the generation, the wipe list and the preferences
//!   are small JSON files under the Matrix directory;
//! - (port) the small records go through [`KvStore`]: files under the Matrix directory on native
//!   ([`crate::platform::FsKv`], the same layout as `native/`), the host's choice in a browser
//!   (`localStorage` by default);
//! - a namespace's store is a directory (`stores/<sha256(ns)[..32]>`) holding matrix-sdk's sqlite
//!   databases, encrypted by the 32-byte key; its single-writer lock is a file beside it. In a
//!   browser it is matrix-sdk's IndexedDB databases named `<prefix><hash>` (see
//!   [`StoreLocation`]), encrypted by the same key.
//!
//! Ported from `native/crates/pa-matrix-session/src/storage.rs`.
//!
//! The wipe ordering is a security property and is kept: the store key is destroyed first, so a
//! store that survives a failed wipe is an undecryptable blob rather than a readable key store.

#[cfg(not(target_family = "wasm"))]
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::platform::{KvStore, SecretStore};
use crate::session::homeserver::HsUrl;

#[cfg(not(target_family = "wasm"))]
pub use crate::platform::create_private_dir;

/// The non-secret half of a stored session, plus the token while it is in memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredSession {
    /// `hsBaseUrl`.
    pub hs_base_url: String,
    /// `hsOrigin`.
    pub hs_origin: String,
    /// `userId`.
    pub user_id: String,
    /// `deviceId`.
    pub device_id: String,
    /// `accessToken`; lives in the secret store on disk.
    pub access_token: String,
    /// `savedAt`, ms since the epoch.
    pub saved_at: u64,
}

impl StoredSession {
    /// The homeserver as an [`HsUrl`].
    pub fn hs(&self) -> HsUrl {
        HsUrl {
            base_url: self.hs_base_url.clone(),
            origin: self.hs_origin.clone(),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct SessionFile {
    #[serde(rename = "paUserId")]
    pa_user_id: String,
    #[serde(rename = "hsBaseUrl")]
    hs_base_url: String,
    #[serde(rename = "hsOrigin")]
    hs_origin: String,
    #[serde(rename = "userId")]
    user_id: String,
    #[serde(rename = "deviceId")]
    device_id: String,
    #[serde(rename = "savedAt")]
    saved_at: u64,
}

/// `storageKey('')` is `pa-mx:_`: an empty pixel-agents id is stored as `_`.
fn pa_key(pa_user_id: &str) -> &str {
    if pa_user_id.is_empty() { "_" } else { pa_user_id }
}

/// First 32 hex characters of SHA-256: file names and secret keys, which may not carry the raw
/// ids (a pixel-agents id or a namespace holds arbitrary characters, and the secret store accepts
/// `[A-Za-z0-9._-]` up to 64).
pub(crate) fn short_hash(s: &str) -> String {
    let d = Sha256::digest(s.as_bytes());
    d.iter().take(16).map(|b| format!("{b:02x}")).collect()
}

/// `cryptoNamespace` with the generation given: `[paUserId || '_', hsOrigin, mxUserId,
/// String(nsgen)]`, each `encodeURIComponent`-ed and joined with `|`. A literal join rather than a
/// hash, so two different inputs can never produce the same namespace.
pub fn namespace_string(pa_user_id: &str, hs_origin: &str, mx_user_id: &str, nsgen: u64) -> String {
    [
        pa_key(pa_user_id).to_owned(),
        hs_origin.to_owned(),
        mx_user_id.to_owned(),
        nsgen.to_string(),
    ]
    .iter()
    .map(|p| crate::js::encode_uri_component(p))
    .collect::<Vec<_>>()
    .join("|")
}

/// `cryptoDbPrefix`.
pub fn db_prefix(ns: &str) -> String {
    format!("pa-mx-crypto:{ns}")
}

/// `cryptoDbNames`: what the TypeScript deletes from IndexedDB; native deletes the directory of
/// the namespace, whose logical names these still are.
pub fn db_names(ns: &str) -> [String; 2] {
    let p = db_prefix(ns);
    [
        format!("{p}::matrix-sdk-crypto"),
        format!("{p}::matrix-sdk-crypto-meta"),
    ]
}

/// `readNsGen`: `parseInt(raw, 10)` (leading digits win: `3x` is 3), a finite value >= 0, else 0.
pub fn parse_nsgen(raw: Option<&str>) -> u64 {
    match raw.and_then(|r| crate::js::parse_int(r, 10)) {
        Some(n) if n.is_finite() && (0.0..9.0e15).contains(&n) => n as u64,
        _ => 0,
    }
}

/// The device-scoped preferences (MATRIX-93). Absent keys read as the defaults (on, off, on); a
/// present value other than `1` reads as off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DevicePrefs {
    /// `Notify me about new messages`.
    pub notify: bool,
    /// `Show the message text`.
    pub notify_body: bool,
    /// `Let others see when I'm typing`.
    pub send_typing: bool,
}

impl Default for DevicePrefs {
    fn default() -> Self {
        DevicePrefs {
            notify: true,
            notify_body: false,
            send_typing: true,
        }
    }
}

/// The result of a wipe.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WipeResult {
    /// Everything of this namespace was deleted.
    pub ok: bool,
    /// Store names that could not be deleted and are now pending.
    pub failed: Vec<String>,
}

/// How long deleting a store may take before it counts as failed (storage.ts:34).
pub const DELETE_TIMEOUT: Duration = Duration::from_secs(3);

/// Where a namespace's matrix-sdk stores live.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreLocation {
    /// Native: a directory of sqlite databases.
    #[cfg(not(target_family = "wasm"))]
    Dir(PathBuf),
    /// Browser: the IndexedDB name prefix matrix-sdk derives its databases from.
    #[cfg(target_family = "wasm")]
    IndexedDb(String),
}

/// Everything the Matrix feature keeps on this device.
#[derive(Clone)]
pub struct LocalState {
    #[cfg(not(target_family = "wasm"))]
    root: PathBuf,
    #[cfg(target_family = "wasm")]
    idb_prefix: String,
    kv: Arc<dyn KvStore>,
    secrets: Arc<dyn SecretStore>,
}

impl std::fmt::Debug for LocalState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalState").finish_non_exhaustive()
    }
}

impl LocalState {
    /// State rooted at `root` (the Matrix directory under the native data directory), secrets in
    /// `secrets`. The records are files under `root`.
    #[cfg(not(target_family = "wasm"))]
    pub fn new(root: PathBuf, secrets: Arc<dyn SecretStore>) -> LocalState {
        let kv = Arc::new(crate::platform::FsKv::new(root.clone()));
        LocalState { root, kv, secrets }
    }

    /// State from [`StorePaths`](crate::session::StorePaths).
    pub fn from_paths(paths: &crate::session::StorePaths, secrets: Arc<dyn SecretStore>) -> LocalState {
        #[cfg(not(target_family = "wasm"))]
        {
            LocalState::new(paths.dir.clone(), secrets)
        }
        #[cfg(target_family = "wasm")]
        {
            LocalState {
                idb_prefix: paths.idb_prefix.clone(),
                kv: paths.kv.clone(),
                secrets,
            }
        }
    }

    /// The Matrix directory.
    #[cfg(not(target_family = "wasm"))]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The record store.
    pub fn kv(&self) -> &Arc<dyn KvStore> {
        &self.kv
    }

    /// Whether secrets can be kept at all.
    pub fn secrets_available(&self) -> bool {
        self.secrets.available()
    }

    /// The file stem of everything per pixel-agents user (a hash, never the raw id).
    pub fn session_file_stem(&self, pa: &str) -> String {
        short_hash(pa_key(pa))
    }

    fn session_key(pa: &str) -> String {
        format!("sessions/{}.json", short_hash(pa_key(pa)))
    }

    fn token_key(pa: &str) -> String {
        format!("mx-token-{}", short_hash(pa_key(pa)))
    }

    fn store_key_name(ns: &str) -> String {
        format!("mx-ck-{}", short_hash(ns))
    }

    /// `loadSession`: a record with a field of the wrong type, a missing token or a record of
    /// another user reads as absent.
    pub fn load_session(&self, pa: &str) -> Option<StoredSession> {
        let raw = self.kv.read(&Self::session_key(pa))?;
        let f: SessionFile = serde_json::from_slice(&raw).ok()?;
        if f.pa_user_id != pa_key(pa) {
            return None;
        }
        let token = self
            .secrets
            .get(&Self::token_key(pa))
            .ok()
            .flatten()
            .filter(|t| !t.is_empty())?;
        Some(StoredSession {
            hs_base_url: f.hs_base_url,
            hs_origin: f.hs_origin,
            user_id: f.user_id,
            device_id: f.device_id,
            access_token: token,
            saved_at: f.saved_at,
        })
    }

    /// `saveSession`. Returns whether it persisted: when the secret store refuses the token
    /// nothing is written at all (no half record), and the session lives for this run only.
    pub fn save_session(&self, pa: &str, s: &StoredSession) -> bool {
        if self.secrets.set(&Self::token_key(pa), &s.access_token).is_err() {
            return false;
        }
        let file = SessionFile {
            pa_user_id: pa_key(pa).to_owned(),
            hs_base_url: s.hs_base_url.clone(),
            hs_origin: s.hs_origin.clone(),
            user_id: s.user_id.clone(),
            device_id: s.device_id.clone(),
            saved_at: s.saved_at,
        };
        let Ok(bytes) = serde_json::to_vec(&file) else {
            return false;
        };
        if self.kv.write(&Self::session_key(pa), &bytes).is_err() {
            let _ = self.secrets.delete(&Self::token_key(pa));
            return false;
        }
        true
    }

    /// `clearSession`: the record and its token.
    pub fn clear_session(&self, pa: &str) {
        self.kv.remove(&Self::session_key(pa));
        let _ = self.secrets.delete(&Self::token_key(pa));
    }

    /// `storedSessionUserIds` (MATRIX-02): every pixel-agents user with a stored session on this
    /// device. A record without its token does not count.
    pub fn stored_session_ids(&self) -> Vec<String> {
        let mut out = Vec::new();
        for key in self.kv.list("sessions") {
            let Some(raw) = self.kv.read(&key) else {
                continue;
            };
            let Ok(f) = serde_json::from_slice::<SessionFile>(&raw) else {
                continue;
            };
            let pa = if f.pa_user_id == "_" {
                String::new()
            } else {
                f.pa_user_id.clone()
            };
            if self.load_session(&pa).is_some() {
                out.push(f.pa_user_id);
            }
        }
        out.sort();
        out
    }

    fn nsgen_key(pa: &str) -> String {
        format!("nsgen/{}", short_hash(pa_key(pa)))
    }

    /// The namespace generation of a pixel-agents user.
    pub fn nsgen(&self, pa: &str) -> u64 {
        let raw = self
            .kv
            .read(&Self::nsgen_key(pa))
            .map(|b| String::from_utf8_lossy(&b).into_owned());
        parse_nsgen(raw.as_deref())
    }

    /// `startFresh`: the next boot derives a new namespace; the stuck one (already undecryptable)
    /// is left untouched on disk.
    pub fn start_fresh(&self, pa: &str) -> bool {
        let gen_ = self.nsgen(pa) + 1;
        self.kv.write(&Self::nsgen_key(pa), gen_.to_string().as_bytes()).is_ok()
    }

    /// `cryptoNamespace`.
    pub fn namespace(&self, pa: &str, hs_origin: &str, mx_user_id: &str) -> String {
        namespace_string(pa, hs_origin, mx_user_id, self.nsgen(pa))
    }

    /// Where a namespace's matrix-sdk stores live.
    pub fn store_location(&self, ns: &str) -> StoreLocation {
        self.location_of(&short_hash(ns))
    }

    fn location_of(&self, name: &str) -> StoreLocation {
        #[cfg(not(target_family = "wasm"))]
        {
            StoreLocation::Dir(self.root.join("stores").join(name))
        }
        #[cfg(target_family = "wasm")]
        {
            StoreLocation::IndexedDb(format!("{}{name}", self.idb_prefix))
        }
    }

    /// The directory holding a namespace's sqlite stores.
    #[cfg(not(target_family = "wasm"))]
    pub fn store_dir(&self, ns: &str) -> PathBuf {
        self.root.join("stores").join(short_hash(ns))
    }

    /// The lock file of a namespace.
    #[cfg(not(target_family = "wasm"))]
    pub fn lock_path(&self, ns: &str) -> PathBuf {
        self.root.join("locks").join(format!("{}.lock", short_hash(ns)))
    }

    /// A scratch directory for key files in flight (inside the store tree, owner-only).
    #[cfg(not(target_family = "wasm"))]
    pub fn scratch_dir(&self) -> PathBuf {
        self.root.join("scratch")
    }

    fn device_marker_key(ns: &str) -> String {
        format!("stores/{}/device-id", short_hash(ns))
    }

    /// The device whose store this namespace holds (DEV-MXS-04), if recorded.
    pub fn store_device(&self, ns: &str) -> Option<String> {
        self.kv
            .read(&Self::device_marker_key(ns))
            .map(|b| String::from_utf8_lossy(&b).trim().to_owned())
    }

    /// Records the device whose store this namespace holds.
    pub fn set_store_device(&self, ns: &str, device: &str) {
        let _ = self.kv.write(&Self::device_marker_key(ns), device.as_bytes());
    }

    /// The device id a soft logout left for a pixel-agents user (DEV-MXS-04).
    pub fn soft_device(&self, pa: &str) -> Option<String> {
        self.kv
            .read(&format!("soft-device/{}", self.session_file_stem(pa)))
            .map(|b| String::from_utf8_lossy(&b).into_owned())
    }

    /// Records (or with `None` forgets) the device id a soft logout keeps.
    pub fn set_soft_device(&self, pa: &str, id: Option<&str>) {
        let key = format!("soft-device/{}", self.session_file_stem(pa));
        match id {
            Some(id) => {
                let _ = self.kv.write(&key, id.as_bytes());
            }
            None => self.kv.remove(&key),
        }
    }

    /// `loadOrCreateStorageKey`: the 32-byte key of a namespace. A stored value that does not
    /// decode to exactly 32 bytes is replaced. `None` when the secret store cannot keep it: a
    /// persistent store under a key nobody can read back later would be undecryptable, so the
    /// caller must use memory instead.
    pub fn load_or_create_store_key(&self, ns: &str) -> Option<[u8; 32]> {
        let name = Self::store_key_name(ns);
        if let Ok(Some(existing)) = self.secrets.get(&name)
            && let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(existing.as_bytes())
            && let Ok(key) = <[u8; 32]>::try_from(bytes.as_slice())
        {
            return Some(key);
        }
        let mut fresh = [0u8; 32];
        getrandom::fill(&mut fresh).ok()?;
        let encoded = base64::engine::general_purpose::STANDARD.encode(fresh);
        self.secrets.set(&name, &encoded).ok()?;
        Some(fresh)
    }

    /// `dropStorageKey`.
    pub fn drop_store_key(&self, ns: &str) {
        let _ = self.secrets.delete(&Self::store_key_name(ns));
    }

    const PENDING_KEY: &'static str = "wipe-pending.json";

    /// `pendingWipeNames`: namespace store names whose deletion did not finish.
    pub fn pending_wipes(&self) -> Vec<String> {
        let Some(raw) = self.kv.read(Self::PENDING_KEY) else {
            return Vec::new();
        };
        match serde_json::from_slice::<serde_json::Value>(&raw) {
            Ok(serde_json::Value::Array(a)) => a.into_iter().filter_map(|v| v.as_str().map(str::to_owned)).collect(),
            _ => Vec::new(),
        }
    }

    fn write_pending(&self, names: &[String]) {
        if names.is_empty() {
            self.kv.remove(Self::PENDING_KEY);
        } else if let Ok(bytes) = serde_json::to_vec(names) {
            let _ = self.kv.write(Self::PENDING_KEY, &bytes);
        }
    }

    /// Deletes one namespace's stores within [`DELETE_TIMEOUT`]; absent is success.
    async fn delete_store(&self, name: &str) -> bool {
        // The device marker is a record of the namespace; it goes with the store.
        self.kv.remove(&format!("stores/{name}/device-id"));
        delete_location(self.location_of(name)).await
    }

    /// `drainPendingWipes`: retries every pending name; returns the ones still failing, which the
    /// caller must refuse to reuse (boot state `wipe-pending`).
    pub async fn drain_pending_wipes(&self) -> Vec<String> {
        let pending = self.pending_wipes();
        if pending.is_empty() {
            return Vec::new();
        }
        let mut still = Vec::new();
        for name in pending {
            if !self.delete_store(&name).await {
                still.push(name);
            }
        }
        self.write_pending(&still);
        still
    }

    /// The pending name of a namespace.
    pub fn pending_name(&self, ns: &str) -> String {
        short_hash(ns)
    }

    /// Deletes the stores of a namespace that are left by another device (DEV-MXS-04).
    pub async fn discard_store(&self, ns: &str) {
        let _ = self.delete_store(&short_hash(ns)).await;
    }

    /// `wipeNamespace` (§4.5 steps 4 and 6-9), after the client has been stopped: the store key
    /// FIRST and unconditionally, then the session record, then the store; failures are merged
    /// into the pending list. Do not reorder.
    pub async fn wipe_namespace(&self, ns: &str, pa: &str) -> WipeResult {
        self.drop_store_key(ns);
        self.clear_session(pa);
        let name = short_hash(ns);
        let ok = self.delete_store(&name).await;
        if ok {
            return WipeResult {
                ok: true,
                failed: Vec::new(),
            };
        }
        let mut merged = self.pending_wipes();
        if !merged.contains(&name) {
            merged.push(name.clone());
        }
        self.write_pending(&merged);
        WipeResult {
            ok: false,
            failed: vec![name],
        }
    }

    const PREFS_KEY: &'static str = "prefs.json";

    /// `readNotifyPrefs`.
    pub fn read_prefs(&self) -> DevicePrefs {
        let defaults = DevicePrefs::default();
        let Some(raw) = self.kv.read(Self::PREFS_KEY) else {
            return defaults;
        };
        let Ok(serde_json::Value::Object(m)) = serde_json::from_slice::<serde_json::Value>(&raw) else {
            return defaults;
        };
        // storage.ts readFlag: absent -> default; present -> `=== '1'`.
        let flag = |k: &str, d: bool| match m.get(k) {
            None => d,
            Some(serde_json::Value::String(s)) => s == "1",
            Some(_) => false,
        };
        DevicePrefs {
            notify: flag("pa-mx-notify", defaults.notify),
            notify_body: flag("pa-mx-notify-body", defaults.notify_body),
            send_typing: flag("pa-mx-send-typing", defaults.send_typing),
        }
    }

    /// `writeNotifyPrefs`. Device-scoped; survives sign-out.
    pub fn write_prefs(&self, p: DevicePrefs) {
        let one = |b: bool| serde_json::Value::String(if b { "1" } else { "0" }.to_owned());
        let v = serde_json::json!({
            "pa-mx-notify": one(p.notify),
            "pa-mx-notify-body": one(p.notify_body),
            "pa-mx-send-typing": one(p.send_typing),
        });
        if let Ok(bytes) = serde_json::to_vec(&v) {
            let _ = self.kv.write(Self::PREFS_KEY, &bytes);
        }
    }

    /// Whether the panel's window was open last time (`pa-mx-win-open`), part of MATRIX-03's
    /// auto-start decision. Written by the host through [`set_window_open`](Self::set_window_open).
    pub fn window_was_open(&self) -> bool {
        self.kv
            .read("win-open")
            .is_some_and(|s| String::from_utf8_lossy(&s).trim() == "1")
    }

    /// Records the window state (`pa-mx-win-open`).
    pub fn set_window_open(&self, open: bool) {
        let _ = self.kv.write("win-open", if open { b"1" } else { b"0" });
    }
}

/// Deletes a store location within [`DELETE_TIMEOUT`]; absent is success.
#[cfg(not(target_family = "wasm"))]
async fn delete_location(loc: StoreLocation) -> bool {
    let StoreLocation::Dir(dir) = loc;
    let task = tokio::task::spawn_blocking(move || match std::fs::remove_dir_all(&dir) {
        Ok(()) => true,
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    });
    matches!(crate::rt::timeout(DELETE_TIMEOUT, task).await, Ok(Ok(true)))
}

/// The IndexedDB databases matrix-sdk 0.20 creates for one store name.
#[cfg(target_family = "wasm")]
pub fn idb_database_names(prefix: &str) -> [String; 4] {
    [
        format!("{prefix}::matrix-sdk-state"),
        format!("{prefix}::matrix-sdk-crypto"),
        format!("{prefix}::matrix-sdk-event-cache"),
        format!("{prefix}::matrix-sdk-media"),
    ]
}

/// Deletes a store location within [`DELETE_TIMEOUT`]; absent is success. A database another tab
/// holds open stays `blocked` and counts as a failure (it goes on the pending list).
#[cfg(target_family = "wasm")]
async fn delete_location(loc: StoreLocation) -> bool {
    let StoreLocation::IndexedDb(prefix) = loc;
    let mut ok = true;
    for name in idb_database_names(&prefix) {
        let done = crate::rt::timeout(DELETE_TIMEOUT, delete_idb(&name)).await;
        ok &= matches!(done, Ok(true));
    }
    ok
}

#[cfg(target_family = "wasm")]
async fn delete_idb(name: &str) -> bool {
    use wasm_bindgen::JsCast as _;
    use wasm_bindgen::closure::Closure;
    let Some(factory) = web_sys::window().and_then(|w| w.indexed_db().ok().flatten()) else {
        return false;
    };
    let Ok(req) = factory.delete_database(name) else {
        return false;
    };
    let (tx, rx) = tokio::sync::oneshot::channel::<bool>();
    let tx = std::rc::Rc::new(std::cell::RefCell::new(Some(tx)));
    let (t1, t2) = (tx.clone(), tx.clone());
    let on_ok = Closure::<dyn FnMut()>::new(move || {
        if let Some(t) = t1.borrow_mut().take() {
            let _ = t.send(true);
        }
    });
    let on_err = Closure::<dyn FnMut()>::new(move || {
        if let Some(t) = t2.borrow_mut().take() {
            let _ = t.send(false);
        }
    });
    req.set_onsuccess(Some(on_ok.as_ref().unchecked_ref()));
    req.set_onerror(Some(on_err.as_ref().unchecked_ref()));
    req.set_onblocked(Some(on_err.as_ref().unchecked_ref()));
    let r = rx.await.unwrap_or(false);
    req.set_onsuccess(None);
    req.set_onerror(None);
    req.set_onblocked(None);
    r
}
